//! Stateful party orchestration built on `party-core`.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use party_core::events::{
    DomainEvent, DomainEventKind, EventBus, REMOVAL_REASON_HOST_REMOVED,
    REMOVAL_REASON_OFFLINE_GRACE_EXPIRED, SKIP_REJECTION_REASON_EXPIRED,
    SKIP_REJECTION_REASON_REJECTED,
};
use party_core::{
    AuditEntry, AuditEvent, AuditLog, CoreError, FairTurnScheduler, GraceWindow, HostOverride,
    JoinOutcome, JoinPolicy, JoinRequest, Lobby, LobbyError, MAX_DISPLAY_NAME_CHARS, ParticipantId,
    PlaybackId, Proposal, ProposalId, Round, SkipMotion, SkipVoteChoice, TrackFeatures, TrackRef,
    Turn, VoteError, VoteOutcome,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Maximum accepted proposal title length (Unicode scalar values).
pub const MAX_PROPOSAL_TITLE_CHARS: usize = 120;

/// Maximum number of playback history entries retained in memory (newest first).
pub const MAX_PLAYBACK_HISTORY_ENTRIES: usize = 50;

/// Maximum number of host-verified track metadata records kept in memory.
pub const MAX_TRACK_METADATA_ENTRIES: usize = 4_096;

/// Maximum length (Unicode scalar values) of a stored track artist string.
pub const MAX_TRACK_ARTIST_CHARS: usize = 200;

/// Reserved stable participant identifier of the party host.
pub const HOST_PARTICIPANT_ID: &str = "host";

/// Schema version of the persisted party session payload.
pub const PARTY_SESSION_VERSION: u32 = 1;

/// Legacy maximum length (Unicode scalar values) of the Host badge label.
///
/// Retained for API compatibility; the badge label is permanently [`DEFAULT_HOST_LABEL`].
pub const MAX_HOST_LABEL_CHARS: usize = 24;

/// Fixed Host badge label.
pub const DEFAULT_HOST_LABEL: &str = "Host";

fn default_host_label() -> String {
    DEFAULT_HOST_LABEL.to_owned()
}

fn deserialize_fixed_host_label<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let _ = serde::de::IgnoredAny::deserialize(deserializer)?;
    Ok(default_host_label())
}

fn serialize_fixed_host_label<S>(_value: &String, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    serializer.serialize_str(DEFAULT_HOST_LABEL)
}

/// Pending auto-filled proposal kept outside the fair scheduler.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoFillProposal {
    /// Proposal identifier visible in snapshots/removal commands.
    pub proposal_id: ProposalId,
    /// Human-readable track title.
    pub title: String,
    /// Media provider key.
    pub provider: String,
    /// Provider-specific source identifier.
    pub source_id: String,
    /// Optional artist metadata used in notifications.
    #[serde(default)]
    pub artist: Option<String>,
    /// Display round for the queue view.
    pub round: u32,
    /// Creation timestamp (Unix seconds).
    #[serde(default)]
    pub created_at_secs: u64,
}

/// Host-verified metadata for one media track key (`provider`, `source_id`).
///
/// All fields are optional/defaulted so old persisted snapshots and callers that only know an
/// artist keep working. Values are host-authoritative: guest submissions may supply a bounded
/// artist fallback, but cached/local availability is only ever written by the host.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackMetadata {
    /// Canonical artist/channel metadata when known.
    #[serde(default)]
    pub artist: Option<String>,
    /// Whether host-verified cached audio exists for this track.
    #[serde(default)]
    pub cached: bool,
    /// Host-verified origin: `"cache"`, `"folder"` or `None` when unknown.
    #[serde(default)]
    pub origin: Option<String>,
}

impl From<&str> for TrackMetadata {
    fn from(artist: &str) -> Self {
        Self {
            artist: Some(artist.to_owned()),
            ..Self::default()
        }
    }
}

impl From<String> for TrackMetadata {
    fn from(artist: String) -> Self {
        Self {
            artist: Some(artist),
            ..Self::default()
        }
    }
}

impl From<Option<&str>> for TrackMetadata {
    fn from(artist: Option<&str>) -> Self {
        Self {
            artist: artist.map(str::to_owned),
            ..Self::default()
        }
    }
}

impl From<Option<String>> for TrackMetadata {
    fn from(artist: Option<String>) -> Self {
        Self {
            artist,
            ..Self::default()
        }
    }
}

/// Final outcome of a playback tracked in the in-memory history.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackOutcome {
    /// Playback is still in progress (or ended without a recorded outcome).
    #[default]
    Playing,
    /// The track played to completion.
    Completed,
    /// The track was skipped by a passed skip vote.
    SkippedByVote,
    /// The track was skipped by the host or another forced clear.
    SkippedByHost,
    /// The track could not be played.
    Failed,
}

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

    /// A host moderation action referenced a proposal that is not pending.
    #[error("pending proposal not found: {0}")]
    ProposalNotFound(ProposalId),

    /// A skip vote request targeted a motion that is already closed for the current playback.
    #[error(
        "skip vote is already closed for this track ({0:?}); use Remove / Moderate to force-skip"
    )]
    SkipVoteClosed(VoteOutcome),

    /// Host identity operations require the host member to exist.
    #[error("the host member has not been created")]
    HostNotCreated,

    /// Host badge label is invalid (control characters or too long).
    #[error("invalid host label: {0}")]
    InvalidHostLabel(String),

    /// An auto-fill proposal cannot be added in the current queue state.
    #[error("auto-fill is not allowed: {0}")]
    AutoFillNotAllowed(String),

    /// A persisted session payload has an unsupported version or invalid shape.
    #[error("invalid persisted party session: {0}")]
    InvalidSession(String),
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
    /// Number of tracks completed normally by this member.
    pub played_count: u64,
    /// Whether this member is the reserved party host.
    pub is_host: bool,
}

/// Pending proposal view.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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
    /// Media provider key (`youtube`, `manual`, ...).
    pub provider: String,
    /// Provider-specific source identifier (video id, manual title, ...).
    pub source_id: String,
    /// Proposer's completed-play count at snapshot time.
    pub played_count: u64,
    /// Sliding round assigned to this proposal (one title per participant per round).
    pub round: u32,
    /// Estimated BPM when analysis is available.
    #[serde(default)]
    pub bpm: Option<f64>,
    /// Broad style tags when analysis is available.
    #[serde(default)]
    pub style_tags: Vec<String>,
    /// Global analysis confidence `0.0..=1.0`.
    #[serde(default)]
    pub analysis_confidence: f32,
    /// Canonical artist/channel metadata when known (host-verified or bounded guest fallback).
    #[serde(default)]
    pub artist: Option<String>,
    /// Whether host-verified cached audio exists for this track.
    #[serde(default)]
    pub cached: bool,
    /// Host-verified origin: `"cache"`, `"folder"` or `None` when unknown.
    #[serde(default)]
    pub origin: Option<String>,
    /// Whether this pending proposal was automatically added by auto-fill.
    #[serde(default)]
    pub auto_filled: bool,
}

/// Currently playing track view.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackView {
    /// Playback instance identifier (scopes skip motions).
    pub playback_id: PlaybackId,
    /// Turn/cycle in which the playback was granted.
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
    /// Proposer's completed-play count at snapshot time.
    pub played_count: u64,
    /// Number of participants who liked this track.
    #[serde(default)]
    pub like_count: u32,
    /// Sorted participant identifiers of participants who liked this track.
    #[serde(default)]
    pub liked_by: Vec<String>,
    /// Canonical artist/channel metadata when known.
    #[serde(default)]
    pub artist: Option<String>,
    /// Whether host-verified cached audio exists for this track.
    #[serde(default)]
    pub cached: bool,
    /// Host-verified origin: `"cache"`, `"folder"` or `None` when unknown.
    #[serde(default)]
    pub origin: Option<String>,
    /// Whether this playback originated from an auto-filled proposal.
    #[serde(default)]
    pub auto_filled: bool,
}

/// One in-memory playback history entry, newest first in the snapshot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackHistoryEntry {
    /// Playback instance identifier.
    pub playback_id: PlaybackId,
    /// Turn/cycle in which the playback was granted.
    pub round: u32,
    /// Participant whose proposal started playing.
    pub participant: ParticipantId,
    /// Display name of the proposer at playback time.
    pub display_name: Option<String>,
    /// Human-readable track title.
    pub title: String,
    /// Media provider key (`youtube`, `soundcloud`, ...).
    pub provider: String,
    /// Provider-specific source identifier.
    pub source_id: String,
    /// Final outcome of this playback.
    #[serde(default)]
    pub outcome: PlaybackOutcome,
    /// Yes votes recorded when a skip vote passed.
    #[serde(default)]
    pub skip_yes: Option<u32>,
    /// No votes recorded when a skip vote passed.
    #[serde(default)]
    pub skip_no: Option<u32>,
    /// Eligible voter count when a skip vote passed.
    #[serde(default)]
    pub skip_eligible: Option<u32>,
    /// Canonical artist/channel metadata when known.
    #[serde(default)]
    pub artist: Option<String>,
    /// Whether host-verified cached audio exists for this track.
    #[serde(default)]
    pub cached: bool,
    /// Host-verified origin: `"cache"`, `"folder"` or `None` when unknown.
    #[serde(default)]
    pub origin: Option<String>,
    /// Whether this playback was promoted from an auto-filled proposal.
    #[serde(default)]
    pub auto_filled: bool,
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
    /// Participant identifiers currently eligible to vote on this motion.
    #[serde(default)]
    pub eligible_participants: Vec<String>,
    /// Yes votes cast.
    pub yes_votes: usize,
    /// No votes cast.
    pub no_votes: usize,
    /// Votes cast so far.
    pub votes_cast: usize,
    /// Whether the motion is still open.
    pub open: bool,
    /// Ballot cast by the reserved host participant, if any.
    #[serde(default)]
    pub host_vote: Option<SkipVoteChoice>,
    /// Participant who opened the skip motion through the guest skip flow, when known.
    #[serde(default)]
    pub requested_by: Option<String>,
    /// Display name of the participant who opened the skip motion, when known.
    #[serde(default)]
    pub requested_by_name: Option<String>,
}

/// Serializable snapshot of the party sent to the UI.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartySnapshot {
    /// Party display name.
    pub party_name: String,
    /// Current admission policy.
    pub join_policy: JoinPolicy,
    /// Pending join requests, in arrival order.
    pub pending_joins: Vec<PendingJoinView>,
    /// Approved members in admission order.
    pub members: Vec<MemberView>,
    /// Pending proposals across all members, in dynamic fair-queue priority order.
    pub pending_proposals: Vec<PendingProposalView>,
    /// Current turn/cycle view.
    ///
    /// Populated with the current turn/cycle number and the ranked participants that still have
    /// pending proposals whenever the queue is non-empty. When no pending proposals remain it
    /// falls back to the explicitly active scheduler round, if any (otherwise `None`).
    pub current_round: Option<Round>,
    /// Currently playing track, if any.
    pub current_playback: Option<PlaybackView>,
    /// In-memory playback history (newest first), used to replay tracks with their cached media.
    pub history: Vec<PlaybackHistoryEntry>,
    /// Skip motion, if any.
    pub skip: Option<SkipView>,
    /// Append-only audit log (chronological).
    pub audit: Vec<AuditEntry>,
    /// Short host badge label displayed by guest/TV surfaces (fixed `"Host"`).
    #[serde(
        default = "default_host_label",
        deserialize_with = "deserialize_fixed_host_label",
        serialize_with = "serialize_fixed_host_label"
    )]
    pub host_label: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PlaybackState {
    playback_id: PlaybackId,
    round: u32,
    proposal: Proposal,
    auto_filled: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SkipRequester {
    participant: ParticipantId,
    display_name: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PersistedTrackMetadataEntry {
    provider: String,
    source_id: String,
    metadata: TrackMetadata,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PersistedTrackFeaturesEntry {
    provider: String,
    source_id: String,
    features: TrackFeatures,
}

/// Versioned durable party state persisted by the Master across app restarts.
///
/// Runtime-only data (playback history, likes, live reachability and the event bus) is
/// intentionally excluded: history/likes have their own persisted stores and reachability is
/// rebuilt from live WebSocket presence on startup.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PersistedPartySession {
    /// Schema version; unknown versions are rejected by `restore_persisted_session`.
    pub version: u32,
    party_name: String,
    lobby: Lobby,
    scheduler: FairTurnScheduler,
    display_names: BTreeMap<ParticipantId, String>,
    proposal_titles: BTreeMap<ProposalId, String>,
    track_metadata: Vec<PersistedTrackMetadataEntry>,
    audit: AuditLog,
    host_participant: Option<ParticipantId>,
    next_participant_seq: u64,
    next_proposal_seq: u64,
    next_playback_seq: u64,
    current_playback: Option<PlaybackState>,
    track_features: Vec<PersistedTrackFeaturesEntry>,
    skip: Option<SkipMotion>,
    skip_requester: Option<SkipRequester>,
    auto_fill: Option<AutoFillProposal>,
    next_auto_fill_seq: u64,
    auto_fill_suppressed: bool,
}

/// In-memory party orchestration service.
#[derive(Debug)]
pub struct PartyService {
    party_name: String,
    lobby: Lobby,
    scheduler: FairTurnScheduler,
    display_names: BTreeMap<ParticipantId, String>,
    proposal_titles: BTreeMap<ProposalId, String>,
    track_metadata: BTreeMap<(String, String), TrackMetadata>,
    audit: AuditLog,
    host_participant: Option<ParticipantId>,
    next_participant_seq: u64,
    next_proposal_seq: u64,
    next_playback_seq: u64,
    current_playback: Option<PlaybackState>,
    history: VecDeque<PlaybackHistoryEntry>,
    track_features: BTreeMap<(String, String), TrackFeatures>,
    likes: BTreeMap<(String, String), BTreeSet<ParticipantId>>,
    skip: Option<SkipMotion>,
    skip_requester: Option<SkipRequester>,
    reachable_participants: Option<BTreeSet<ParticipantId>>,
    events: Arc<EventBus>,
    auto_fill: Option<AutoFillProposal>,
    next_auto_fill_seq: u64,
    auto_fill_suppressed: bool,
}

impl PartyService {
    /// Creates a new party with an empty queue and an open lobby.
    ///
    /// Under the default [`JoinPolicy::Open`] lobby, guests are admitted immediately and can
    /// submit proposals without waiting for host approval. Use
    /// [`PartyService::new_with_policy`] to start in approval-required or closed mode.
    #[must_use]
    pub fn new(party_name: impl Into<String>) -> Self {
        Self::new_with_policy(party_name, JoinPolicy::Open)
    }

    /// Creates a new party with an empty queue and the given lobby admission policy.
    #[must_use]
    pub fn new_with_policy(party_name: impl Into<String>, policy: JoinPolicy) -> Self {
        Self::new_with_policy_and_events(party_name, policy, Arc::new(EventBus::new()))
    }

    /// Creates a new party sharing the given domain event bus.
    ///
    /// Authoritative transitions publish their domain events on `events` after the state
    /// mutation succeeds. Callers can subscribe before creating the service to observe every
    /// transition.
    #[must_use]
    pub fn new_with_policy_and_events(
        party_name: impl Into<String>,
        policy: JoinPolicy,
        events: Arc<EventBus>,
    ) -> Self {
        let name = party_name.into();
        let trimmed = name.trim();
        let party_name = if trimmed.is_empty() {
            "Party".to_owned()
        } else {
            trimmed.to_owned()
        };
        Self {
            party_name,
            lobby: Lobby::new(policy),
            scheduler: FairTurnScheduler::default(),
            display_names: BTreeMap::new(),
            proposal_titles: BTreeMap::new(),
            track_metadata: BTreeMap::new(),
            audit: AuditLog::new(),
            host_participant: None,
            next_participant_seq: 0,
            next_proposal_seq: 0,
            next_playback_seq: 0,
            current_playback: None,
            history: VecDeque::new(),
            track_features: BTreeMap::new(),
            likes: BTreeMap::new(),
            skip: None,
            skip_requester: None,
            reachable_participants: None,
            events,
            auto_fill: None,
            next_auto_fill_seq: 0,
            auto_fill_suppressed: false,
        }
    }

    /// Returns a clone of the shared domain event bus.
    pub fn event_bus(&self) -> Arc<EventBus> {
        Arc::clone(&self.events)
    }

    /// Returns whether `participant` is the reserved local host.
    fn is_host_participant(&self, participant: &ParticipantId) -> bool {
        self.host_participant.as_ref() == Some(participant)
            || participant.as_str() == HOST_PARTICIPANT_ID
    }

    /// Returns whether an approved participant is currently reachable for skip voting.
    ///
    /// The host is always locally reachable. When no reachability snapshot was supplied, all
    /// approved members are treated as reachable for local/service-level use.
    fn participant_reachable(&self, participant: &ParticipantId) -> bool {
        self.is_host_participant(participant)
            || self.reachable_participants.is_none()
            || self
                .reachable_participants
                .as_ref()
                .is_some_and(|reachable| reachable.contains(participant))
    }

    /// Builds the eligible-voter set for a new skip motion from approved reachable members.
    fn eligible_voter_set(&self) -> BTreeSet<ParticipantId> {
        self.lobby
            .approved_members()
            .into_iter()
            .filter(|request| self.participant_reachable(&request.participant))
            .map(|request| request.participant.clone())
            .collect()
    }

    /// Replaces the heartbeat-verified reachable participant snapshot from the transport layer.
    ///
    /// The host is always treated as reachable locally even if omitted from `reachable`.
    /// Returns `true` when an open skip motion changed (an unvoted eligible voter was dropped
    /// and/or the motion reached a final outcome) and callers should broadcast a fresh snapshot.
    pub fn set_reachable_participants(
        &mut self,
        reachable: impl IntoIterator<Item = ParticipantId>,
    ) -> bool {
        self.reachable_participants = Some(reachable.into_iter().collect());
        self.prune_unreachable_skip_voters()
    }

    /// Marks one participant reachable/unreachable and re-evaluates an open skip motion.
    ///
    /// Calling this before any reachability snapshot initializes tracking from the current
    /// approved members. Reachability growth never re-adds voters removed from an open motion.
    pub fn mark_participant_reachable(
        &mut self,
        participant: &ParticipantId,
        reachable: bool,
    ) -> bool {
        if self.reachable_participants.is_none() {
            let approved = self
                .lobby
                .approved_members()
                .into_iter()
                .map(|request| request.participant.clone())
                .collect();
            self.reachable_participants = Some(approved);
        }
        let Some(set) = self.reachable_participants.as_mut() else {
            return false;
        };
        if reachable {
            set.insert(participant.clone());
        } else {
            set.remove(participant);
        }
        self.prune_unreachable_skip_voters()
    }

    fn prune_unreachable_skip_voters(&mut self) -> bool {
        let candidates: Vec<ParticipantId> = {
            let Some(motion) = self.skip.as_ref() else {
                return false;
            };
            if !motion.is_open() {
                return false;
            }
            motion
                .eligible_voter_ids()
                .into_iter()
                .filter(|voter| motion.vote_of(voter).is_none())
                .filter(|voter| {
                    !self.lobby.is_approved(voter) || !self.participant_reachable(voter)
                })
                .collect()
        };
        let mut changed = false;
        for voter in candidates {
            if self.prune_skip_voter(&voter) {
                changed = true;
            }
            if self.skip.as_ref().is_none_or(|motion| !motion.is_open()) {
                break;
            }
        }
        changed
    }

    /// Removes one unvoted voter from an open skip motion and publishes any final outcome once.
    fn prune_skip_voter(&mut self, voter: &ParticipantId) -> bool {
        let Some(playback) = self
            .current_playback
            .as_ref()
            .map(|playback| playback.playback_id.clone())
        else {
            return false;
        };
        let (outcome, yes_votes, no_votes, eligible_voters) = {
            let Some(motion) = self.skip.as_mut() else {
                return false;
            };
            if motion.playback_id() != &playback
                || !motion.is_open()
                || !motion.is_eligible(voter)
                || motion.vote_of(voter).is_some()
            {
                return false;
            }
            let outcome = motion.remove_eligible_voter(voter);
            (
                outcome,
                motion.yes_votes(),
                motion.no_votes(),
                motion.eligible_count(),
            )
        };
        if matches!(outcome, VoteOutcome::Passed | VoteOutcome::Rejected) {
            self.finish_skip_resolution(
                &playback,
                outcome,
                yes_votes,
                no_votes,
                eligible_voters,
                None,
            );
        }
        true
    }

    fn finish_skip_resolution(
        &mut self,
        playback: &PlaybackId,
        outcome: VoteOutcome,
        yes_votes: usize,
        no_votes: usize,
        eligible_voters: usize,
        actor: Option<&ParticipantId>,
    ) {
        self.audit.record(AuditEvent::VoteResolved {
            playback: playback.clone(),
            outcome,
        });
        let kind = if outcome == VoteOutcome::Passed {
            DomainEventKind::SkipVotePassed {
                playback_id: playback.to_string(),
                yes_votes: u32::try_from(yes_votes).unwrap_or(u32::MAX),
                no_votes: u32::try_from(no_votes).unwrap_or(u32::MAX),
                eligible_voters: u32::try_from(eligible_voters).unwrap_or(u32::MAX),
            }
        } else {
            DomainEventKind::SkipVoteRejected {
                playback_id: playback.to_string(),
                reason: SKIP_REJECTION_REASON_REJECTED.to_owned(),
            }
        };
        let mut event = DomainEvent::new(Self::now_unix_secs(), kind);
        if let Some(actor) = actor {
            let display_name = self.display_names.get(actor).cloned();
            event = event.with_actor(actor.as_str(), display_name);
        }
        let event = self.event_with_playback_track(event, playback);
        self.events.publish(event);
    }

    fn now_unix_secs() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_secs())
    }

    fn publish_participant_event(
        &self,
        kind: DomainEventKind,
        participant: &ParticipantId,
        display_name: Option<String>,
    ) {
        let event = DomainEvent::new(Self::now_unix_secs(), kind)
            .with_actor(participant.as_str(), display_name);
        self.events.publish(event);
    }

    fn playback_track_details(
        &self,
        playback_id: &PlaybackId,
    ) -> Option<(String, String, Option<String>)> {
        if let Some(playback) = &self.current_playback
            && &playback.playback_id == playback_id
        {
            let title = self
                .proposal_titles
                .get(&playback.proposal.id)
                .cloned()
                .or_else(|| {
                    self.history
                        .iter()
                        .find(|entry| &entry.playback_id == playback_id)
                        .map(|entry| entry.title.clone())
                });
            return Some((
                playback.proposal.track.provider.clone(),
                playback.proposal.track.source_id.clone(),
                title,
            ));
        }
        self.history
            .iter()
            .find(|entry| &entry.playback_id == playback_id)
            .map(|entry| {
                (
                    entry.provider.clone(),
                    entry.source_id.clone(),
                    Some(entry.title.clone()),
                )
            })
    }

    fn event_with_playback_track(
        &self,
        mut event: DomainEvent,
        playback_id: &PlaybackId,
    ) -> DomainEvent {
        if let Some((provider, source_id, title)) = self.playback_track_details(playback_id) {
            event = event.with_track(provider, source_id, title);
        }
        event
    }

    fn track_title_for_key(&self, provider: &str, source_id: &str) -> Option<String> {
        if let Some(playback) = &self.current_playback
            && playback.proposal.track.provider == provider
            && playback.proposal.track.source_id == source_id
        {
            if let Some(title) = self.proposal_titles.get(&playback.proposal.id) {
                return Some(title.clone());
            }
            if let Some(entry) = self
                .history
                .iter()
                .find(|entry| entry.playback_id == playback.playback_id)
            {
                return Some(entry.title.clone());
            }
        }
        if let Some(entry) = self
            .history
            .iter()
            .find(|entry| entry.provider == provider && entry.source_id == source_id)
        {
            return Some(entry.title.clone());
        }
        for (_, proposal) in self.scheduler.ranked_pending_with_round() {
            if proposal.track.provider == provider
                && proposal.track.source_id == source_id
                && let Some(title) = self.proposal_titles.get(&proposal.id)
            {
                return Some(title.clone());
            }
        }
        None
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

    /// Returns the active explicitly-started round, if any.
    ///
    /// The serializable [`PartyService::snapshot`] additionally exposes a live `current_round`
    /// derived from ranked participants whenever proposals are pending, even without an
    /// explicit round.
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

    /// Returns the highest-priority pending proposal in the dynamic fair queue.
    ///
    /// This is the proposal that the next granted turn would play, without mutating state.
    #[must_use]
    pub fn peek_next_turn(&self) -> Option<Proposal> {
        self.scheduler.next_pending_proposal()
    }

    /// Returns the `(provider, source_id)` of the highest-priority pending proposal, used to
    /// prefetch the next track while the current one is playing.
    ///
    /// This is a best-effort hint: fairness order is computed from the state at call time, and
    /// the cached file is simply reused when that track eventually reaches playback.
    #[must_use]
    pub fn next_pending_track(&self) -> Option<(String, String)> {
        self.peek_next_turn().map(|proposal| {
            (
                proposal.track.provider.clone(),
                proposal.track.source_id.clone(),
            )
        })
    }

    /// Ensures the reserved Host participant exists as an approved party member.
    ///
    /// The host always uses the stable [`HOST_PARTICIPANT_ID`] (`"host"`) participant id and
    /// is admitted even when the lobby policy is `ApprovalRequired` or `Closed`. The display
    /// name is trimmed; an empty name defaults to `"Host"`. A name already taken by another
    /// pending or approved participant returns [`ServiceError::DisplayNameTaken`].
    ///
    /// This method is idempotent: once created, subsequent calls return the existing host id
    /// without changing its display name. The host is a normal fairness participant (it can
    /// propose tracks and accumulates a played count) while keeping all host moderation powers.
    pub fn ensure_host_member(
        &mut self,
        display_name: impl Into<String>,
    ) -> Result<ParticipantId, ServiceError> {
        if let Some(host) = &self.host_participant {
            return Ok(host.clone());
        }

        let raw = display_name.into();
        let trimmed = raw.trim();
        let chosen = if trimmed.is_empty() { "Host" } else { trimmed };
        if chosen.chars().count() > MAX_DISPLAY_NAME_CHARS {
            return Err(LobbyError::DisplayNameTooLong {
                max: MAX_DISPLAY_NAME_CHARS,
            }
            .into());
        }
        if self.display_name_taken(chosen) {
            return Err(ServiceError::DisplayNameTaken(chosen.to_owned()));
        }

        let host = ParticipantId::new(HOST_PARTICIPANT_ID);
        let request = self.lobby.add_approved(host.clone(), chosen)?;
        self.scheduler.add_participant(host.clone())?;
        self.display_names
            .insert(host.clone(), request.display_name);
        self.host_participant = Some(host.clone());
        self.audit.record(AuditEvent::JoinAdmitted {
            participant: host.clone(),
        });
        Ok(host)
    }

    /// Exports the durable party state for restart recovery.
    #[must_use]
    pub fn persisted_session(&self) -> PersistedPartySession {
        PersistedPartySession {
            version: PARTY_SESSION_VERSION,
            party_name: self.party_name.clone(),
            lobby: self.lobby.clone(),
            scheduler: self.scheduler.clone(),
            display_names: self.display_names.clone(),
            proposal_titles: self.proposal_titles.clone(),
            track_metadata: self
                .track_metadata
                .iter()
                .map(
                    |((provider, source_id), metadata)| PersistedTrackMetadataEntry {
                        provider: provider.clone(),
                        source_id: source_id.clone(),
                        metadata: metadata.clone(),
                    },
                )
                .collect(),
            audit: self.audit.clone(),
            host_participant: self.host_participant.clone(),
            next_participant_seq: self.next_participant_seq,
            next_proposal_seq: self.next_proposal_seq,
            next_playback_seq: self.next_playback_seq,
            current_playback: self.current_playback.clone(),
            track_features: self
                .track_features
                .iter()
                .map(
                    |((provider, source_id), features)| PersistedTrackFeaturesEntry {
                        provider: provider.clone(),
                        source_id: source_id.clone(),
                        features: features.clone(),
                    },
                )
                .collect(),
            skip: self.skip.clone(),
            skip_requester: self.skip_requester.clone(),
            auto_fill: self.auto_fill.clone(),
            next_auto_fill_seq: self.next_auto_fill_seq,
            auto_fill_suppressed: self.auto_fill_suppressed,
        }
    }

    /// Restores a previously exported party session into this service.
    ///
    /// The shared event bus is preserved; runtime-only fields (playback history, likes and
    /// live reachability) start empty and are seeded by their own stores/presence transport.
    /// Unknown versions or payloads without a valid host member are rejected without mutating
    /// the current service so the caller can fall back to a clean room.
    pub fn restore_persisted_session(
        &mut self,
        session: PersistedPartySession,
    ) -> Result<(), ServiceError> {
        if session.version != PARTY_SESSION_VERSION {
            return Err(ServiceError::InvalidSession(format!(
                "unsupported party session version {}",
                session.version
            )));
        }
        let host_valid = session.host_participant.as_ref().is_some_and(|host| {
            session.lobby.is_approved(host) && session.scheduler.pending_count(host).is_some()
        });
        if !host_valid {
            return Err(ServiceError::InvalidSession(
                "persisted party session has no valid host member".to_owned(),
            ));
        }
        let mut track_metadata = BTreeMap::new();
        for entry in session.track_metadata {
            if let Some(key) = Self::normalized_track_key(&entry.provider, &entry.source_id) {
                track_metadata.insert(key, entry.metadata);
            }
        }
        let mut track_features = BTreeMap::new();
        for entry in session.track_features {
            if let Some(key) = Self::normalized_track_key(&entry.provider, &entry.source_id) {
                track_features.insert(key, entry.features);
            }
        }
        let events = Arc::clone(&self.events);
        let current_playback = session.current_playback;
        let skip = session.skip;
        let skip_requester = session.skip_requester;
        let auto_fill = session.auto_fill;
        *self = Self {
            party_name: session.party_name,
            lobby: session.lobby,
            scheduler: session.scheduler,
            display_names: session.display_names,
            proposal_titles: session.proposal_titles,
            track_metadata,
            audit: session.audit,
            host_participant: session.host_participant,
            next_participant_seq: session.next_participant_seq,
            next_proposal_seq: session.next_proposal_seq,
            next_playback_seq: session.next_playback_seq,
            current_playback,
            history: VecDeque::new(),
            track_features,
            likes: BTreeMap::new(),
            skip,
            skip_requester,
            reachable_participants: None,
            events,
            auto_fill,
            next_auto_fill_seq: session.next_auto_fill_seq,
            auto_fill_suppressed: session.auto_fill_suppressed,
        };
        Ok(())
    }

    /// Starts a fresh room: removes every guest participant, pending join request, queue
    /// proposal, current playback, skip and auto-fill state while keeping the host identity,
    /// join policy, library-level likes/track metadata/features and monotonic identifier
    /// sequences (so new ids never collide with persisted history or revoked sessions).
    pub fn start_new_room(&mut self) -> Result<ParticipantId, ServiceError> {
        let host_name = self
            .host_participant
            .as_ref()
            .and_then(|host| self.display_names.get(host).cloned())
            .unwrap_or_else(default_host_label);
        let party_name = self.party_name.clone();
        let join_policy = self.lobby.policy();
        let next_participant_seq = self.next_participant_seq;
        let next_proposal_seq = self.next_proposal_seq;
        let next_playback_seq = self.next_playback_seq;
        let next_auto_fill_seq = self.next_auto_fill_seq;
        let events = Arc::clone(&self.events);
        let track_metadata = std::mem::take(&mut self.track_metadata);
        let track_features = std::mem::take(&mut self.track_features);
        let likes = std::mem::take(&mut self.likes);
        *self = Self {
            party_name,
            lobby: Lobby::new(join_policy),
            scheduler: FairTurnScheduler::default(),
            display_names: BTreeMap::new(),
            proposal_titles: BTreeMap::new(),
            track_metadata,
            audit: AuditLog::new(),
            host_participant: None,
            next_participant_seq,
            next_proposal_seq,
            next_playback_seq,
            current_playback: None,
            history: VecDeque::new(),
            track_features,
            likes,
            skip: None,
            skip_requester: None,
            reachable_participants: None,
            events,
            auto_fill: None,
            next_auto_fill_seq,
            auto_fill_suppressed: false,
        };
        self.ensure_host_member(host_name)
    }

    /// Returns the reserved host participant id once the host has been created.
    #[must_use]
    pub fn host_participant(&self) -> Option<&ParticipantId> {
        self.host_participant.as_ref()
    }

    /// Returns the host display name after any customization.
    #[must_use]
    pub fn host_display_name(&self) -> Option<String> {
        let host = self.host_participant.as_ref()?;
        self.display_names.get(host).cloned()
    }

    /// Returns the fixed short Host badge label (`"Host"`).
    #[must_use]
    pub fn host_label(&self) -> &str {
        DEFAULT_HOST_LABEL
    }

    fn effective_display_name<'a>(&'a self, request: &'a JoinRequest) -> &'a str {
        if self.host_participant.as_ref() == Some(&request.participant) {
            self.display_names
                .get(&request.participant)
                .map_or(request.display_name.as_str(), String::as_str)
        } else {
            request.display_name.as_str()
        }
    }

    /// Renames the reserved host member while keeping the `host` participant id stable.
    ///
    /// The display name is trimmed, must not contain control characters, defaults to `"Host"`
    /// when empty and rejects case-insensitive collisions with pending or approved guests.
    pub fn set_host_display_name(
        &mut self,
        display_name: impl Into<String>,
    ) -> Result<(), ServiceError> {
        let host = self
            .host_participant
            .clone()
            .ok_or(ServiceError::HostNotCreated)?;
        let raw = display_name.into();
        if raw.chars().any(char::is_control) {
            return Err(LobbyError::EmptyDisplayName.into());
        }
        let trimmed = raw.trim();
        let chosen = if trimmed.is_empty() { "Host" } else { trimmed };
        if chosen.chars().count() > MAX_DISPLAY_NAME_CHARS {
            return Err(LobbyError::DisplayNameTooLong {
                max: MAX_DISPLAY_NAME_CHARS,
            }
            .into());
        }
        if self.display_name_taken_except(chosen, Some(&host)) {
            return Err(ServiceError::DisplayNameTaken(chosen.to_owned()));
        }
        let chosen = chosen.to_owned();
        self.display_names.insert(host.clone(), chosen.clone());
        for entry in &mut self.history {
            if entry.participant == host {
                entry.display_name = Some(chosen.clone());
            }
        }
        if let Some(requester) = self.skip_requester.as_mut()
            && requester.participant == host
        {
            requester.display_name = Some(chosen);
        }
        Ok(())
    }

    /// Legacy setter retained for API compatibility; the Host badge label is permanently `"Host"`.
    pub fn set_host_label(&mut self, _label: impl Into<String>) -> Result<(), ServiceError> {
        Ok(())
    }

    fn display_name_taken_except(&self, candidate: &str, exclude: Option<&ParticipantId>) -> bool {
        let lowered = candidate.to_lowercase();
        self.lobby
            .pending_requests()
            .iter()
            .chain(self.lobby.approved_members())
            .filter(|request| exclude.is_none_or(|id| &request.participant != id))
            .any(|request| self.effective_display_name(request).to_lowercase() == lowered)
    }

    fn display_name_taken(&self, candidate: &str) -> bool {
        self.display_name_taken_except(candidate, None)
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

        let approved = outcome == JoinOutcome::Admitted;
        if approved {
            self.scheduler.add_participant(participant.clone())?;
            self.audit.record(AuditEvent::JoinAdmitted {
                participant: participant.clone(),
            });
        }

        let display_name = trimmed.to_owned();
        self.publish_participant_event(
            DomainEventKind::GuestJoinRequested,
            &participant,
            Some(display_name.clone()),
        );
        if approved {
            self.publish_participant_event(
                DomainEventKind::GuestJoinApproved,
                &participant,
                Some(display_name.clone()),
            );
        }

        Ok(JoinResult {
            participant,
            display_name,
            outcome,
        })
    }

    /// Re-registers a returning session's existing participant identity after leave, rejection
    /// or another transient absence.
    ///
    /// The participant id is preserved when it is free in the lobby; display-name uniqueness is
    /// checked against other identities only. The current join policy still applies (open lobby
    /// admits immediately, approval-required queues a fresh pending request). Pending proposals
    /// preserved from an explicit leave keep their scheduler slot, so re-adding is idempotent.
    pub fn request_rejoin(
        &mut self,
        participant: ParticipantId,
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
        if self.display_name_taken_except(trimmed, Some(&participant)) {
            return Err(ServiceError::DisplayNameTaken(trimmed.to_owned()));
        }
        if let Some(sequence) = participant
            .as_str()
            .strip_prefix("p-")
            .and_then(|value| value.parse::<u64>().ok())
        {
            self.next_participant_seq = self.next_participant_seq.max(sequence.saturating_add(1));
        }
        let outcome = self.lobby.request_join(participant.clone(), trimmed)?;
        self.display_names
            .insert(participant.clone(), trimmed.to_owned());
        self.audit.record(AuditEvent::JoinRequested {
            participant: participant.clone(),
        });
        let approved = outcome == JoinOutcome::Admitted;
        if approved {
            self.ensure_scheduler_participant(&participant)?;
            self.audit.record(AuditEvent::JoinAdmitted {
                participant: participant.clone(),
            });
        }
        let display_name = trimmed.to_owned();
        self.publish_participant_event(
            DomainEventKind::GuestJoinRequested,
            &participant,
            Some(display_name.clone()),
        );
        if approved {
            self.publish_participant_event(
                DomainEventKind::GuestJoinApproved,
                &participant,
                Some(display_name.clone()),
            );
        }
        Ok(JoinResult {
            participant,
            display_name,
            outcome,
        })
    }

    /// Adds a participant to the scheduler rotation unless it already has a preserved slot.
    fn ensure_scheduler_participant(
        &mut self,
        participant: &ParticipantId,
    ) -> Result<(), CoreError> {
        if self.scheduler.contains_participant(participant) {
            return Ok(());
        }
        self.scheduler.add_participant(participant.clone())
    }

    /// Approves a pending join request and adds the participant to the rotation.
    pub fn approve_join(
        &mut self,
        participant: &ParticipantId,
    ) -> Result<JoinRequest, ServiceError> {
        let request = self.lobby.approve(participant)?;
        self.ensure_scheduler_participant(&request.participant)?;
        self.audit.record(AuditEvent::JoinAdmitted {
            participant: request.participant.clone(),
        });
        self.publish_participant_event(
            DomainEventKind::GuestJoinApproved,
            &request.participant,
            Some(request.display_name.clone()),
        );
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
        if let Some(features) = self.track_features.get(&(
            proposal.track.provider.clone(),
            proposal.track.source_id.clone(),
        )) {
            self.scheduler
                .set_proposal_features(&proposal.id, features.clone());
        }
        self.audit.record(AuditEvent::ProposalSubmitted {
            participant: participant.clone(),
            proposal: proposal.id.clone(),
        });
        // User intent always wins: drop any pending auto-fill and suppress re-adding it until
        // the next playback/empty transition after user activity.
        if let Some(auto) = self.auto_fill.take() {
            self.record_auto_fill_removed(&auto.proposal_id, "user_proposal");
        }
        self.auto_fill_suppressed = true;
        Ok(proposal)
    }

    /// Submits an external proposal together with optional provider artist/channel metadata.
    ///
    /// The artist is kept in the host-verified track metadata map keyed by provider/source id
    /// (used by lyrics lookup, snapshot views and persisted history replay). When host metadata
    /// already exists for the track it is never overwritten by the guest-supplied fallback.
    pub fn submit_external_proposal_with_artist(
        &mut self,
        participant: &ParticipantId,
        title: impl AsRef<str>,
        provider: impl AsRef<str>,
        source_id: impl AsRef<str>,
        artist: Option<&str>,
    ) -> Result<Proposal, ServiceError> {
        let proposal = self.submit_external_proposal(participant, title, provider, source_id)?;
        if let Some(artist) = artist
            && self
                .track_artist(&proposal.track.provider, &proposal.track.source_id)
                .is_none()
        {
            self.set_track_artist(&proposal.track.provider, &proposal.track.source_id, artist);
        }
        Ok(proposal)
    }

    fn normalized_track_key(provider: &str, source_id: &str) -> Option<(String, String)> {
        let provider = provider.trim().to_ascii_lowercase();
        let source_id = source_id.trim();
        if provider.is_empty()
            || provider.chars().count() > 32
            || provider.chars().any(char::is_control)
            || source_id.is_empty()
            || source_id.chars().count() > 256
            || source_id.chars().any(char::is_control)
        {
            return None;
        }
        Some((provider, source_id.to_owned()))
    }

    fn sanitize_track_artist(artist: &str) -> Option<String> {
        let trimmed = artist.trim();
        if trimmed.is_empty()
            || trimmed.chars().count() > MAX_TRACK_ARTIST_CHARS
            || trimmed.chars().any(char::is_control)
        {
            return None;
        }
        Some(trimmed.to_owned())
    }

    fn sanitize_track_origin(origin: Option<&str>) -> Option<String> {
        let normalized = origin?.trim().to_ascii_lowercase();
        match normalized.as_str() {
            "cache" | "folder" => Some(normalized),
            _ => None,
        }
    }

    fn sanitize_track_metadata(mut metadata: TrackMetadata) -> TrackMetadata {
        metadata.artist = metadata
            .artist
            .as_deref()
            .and_then(Self::sanitize_track_artist);
        metadata.origin = Self::sanitize_track_origin(metadata.origin.as_deref());
        metadata
    }

    fn insert_track_metadata(&mut self, key: (String, String), metadata: TrackMetadata) {
        let metadata = Self::sanitize_track_metadata(metadata);
        if metadata.artist.is_none() && !metadata.cached && metadata.origin.is_none() {
            self.track_metadata.remove(&key);
            return;
        }
        if !self.track_metadata.contains_key(&key)
            && self.track_metadata.len() >= MAX_TRACK_METADATA_ENTRIES
            && let Some(oldest) = self.track_metadata.keys().next().cloned()
        {
            self.track_metadata.remove(&oldest);
        }
        self.track_metadata.insert(key, metadata);
    }

    /// Stores bounded host-verified metadata for a track key.
    ///
    /// Invalid provider/source keys are ignored. Blank or control-only artists and unknown
    /// origin values are sanitized away instead of being stored.
    pub fn set_track_metadata<M: Into<TrackMetadata>>(
        &mut self,
        provider: &str,
        source_id: &str,
        metadata: M,
    ) {
        let Some(key) = Self::normalized_track_key(provider, source_id) else {
            return;
        };
        self.insert_track_metadata(key, metadata.into());
    }

    /// Stores host-verified cache/local availability for a track key without touching its artist.
    pub fn set_track_availability(
        &mut self,
        provider: &str,
        source_id: &str,
        cached: bool,
        origin: Option<&str>,
    ) {
        let Some(key) = Self::normalized_track_key(provider, source_id) else {
            return;
        };
        let mut metadata = self.track_metadata.get(&key).cloned().unwrap_or_default();
        metadata.cached = cached;
        metadata.origin = Self::sanitize_track_origin(origin);
        self.insert_track_metadata(key, metadata);
    }

    /// Stores bounded artist/channel metadata for a track key.
    pub fn set_track_artist(&mut self, provider: &str, source_id: &str, artist: &str) {
        let Some(key) = Self::normalized_track_key(provider, source_id) else {
            return;
        };
        let Some(artist) = Self::sanitize_track_artist(artist) else {
            return;
        };
        let mut metadata = self.track_metadata.get(&key).cloned().unwrap_or_default();
        metadata.artist = Some(artist);
        self.insert_track_metadata(key, metadata);
    }

    /// Returns stored artist/channel metadata for a track key, when known.
    #[must_use]
    pub fn track_artist(&self, provider: &str, source_id: &str) -> Option<&str> {
        let key = Self::normalized_track_key(provider, source_id)?;
        self.track_metadata
            .get(&key)
            .and_then(|metadata| metadata.artist.as_deref())
    }

    /// Returns host-verified metadata for a track key, when known.
    #[must_use]
    pub fn track_metadata(&self, provider: &str, source_id: &str) -> Option<&TrackMetadata> {
        let key = Self::normalized_track_key(provider, source_id)?;
        self.track_metadata.get(&key)
    }

    /// Returns a snapshot of all known track artist metadata (used when persisting history).
    #[must_use]
    pub fn track_artists_snapshot(&self) -> BTreeMap<(String, String), String> {
        self.track_metadata
            .iter()
            .filter_map(|(key, metadata)| {
                metadata
                    .artist
                    .as_ref()
                    .map(|artist| (key.clone(), artist.clone()))
            })
            .collect()
    }

    /// Returns a snapshot of all host-verified track metadata records.
    #[must_use]
    pub fn track_metadata_snapshot(&self) -> BTreeMap<(String, String), TrackMetadata> {
        self.track_metadata.clone()
    }

    fn metadata_for_snapshot(&self, provider: &str, source_id: &str) -> TrackMetadata {
        self.track_metadata(provider, source_id)
            .cloned()
            .unwrap_or_default()
    }

    /// Updates analysis features for a media track and re-sorts affected rounds.
    pub fn set_track_features(&mut self, provider: &str, source_id: &str, features: TrackFeatures) {
        self.track_features.insert(
            (provider.to_owned(), source_id.to_owned()),
            features.clone(),
        );
        self.scheduler
            .set_track_features(provider, source_id, features);
    }

    /// Returns cached analysis features for a media track.
    #[must_use]
    pub fn track_features(&self, provider: &str, source_id: &str) -> Option<&TrackFeatures> {
        self.track_features
            .get(&(provider.to_owned(), source_id.to_owned()))
    }

    fn validate_track_key(
        provider: &str,
        source_id: &str,
    ) -> Result<(String, String), ServiceError> {
        let provider = provider.trim();
        let source_id = source_id.trim();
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
        Ok((provider.to_owned(), source_id.to_owned()))
    }

    /// Toggles a participant's like on a track.
    ///
    /// Requires an approved member or the host participant. Returns `true` when the participant
    /// liked the track now and `false` when the like was removed. Provider and source identifier
    /// are trimmed and validated.
    pub fn toggle_track_like(
        &mut self,
        participant: &ParticipantId,
        provider: &str,
        source_id: &str,
    ) -> Result<bool, ServiceError> {
        if !self.lobby.is_approved(participant)
            && self.host_participant.as_ref() != Some(participant)
        {
            return Err(ServiceError::NotApproved(participant.clone()));
        }
        let (provider, source_id) = Self::validate_track_key(provider, source_id)?;
        let key = (provider.clone(), source_id.clone());
        let now_liked = {
            let likers = self.likes.entry(key.clone()).or_default();
            let now_liked = if likers.contains(participant) {
                likers.remove(participant);
                false
            } else {
                likers.insert(participant.clone());
                true
            };
            if !now_liked && likers.is_empty() {
                self.likes.remove(&key);
            }
            now_liked
        };
        let like_count = self
            .likes
            .get(&key)
            .map_or(0, |likers| u32::try_from(likers.len()).unwrap_or(u32::MAX));
        let kind = if now_liked {
            DomainEventKind::TrackLiked {
                provider: provider.clone(),
                source_id: source_id.clone(),
                like_count,
            }
        } else {
            DomainEventKind::TrackUnliked {
                provider: provider.clone(),
                source_id: source_id.clone(),
                like_count,
            }
        };
        let title = self.track_title_for_key(&provider, &source_id);
        let display_name = self.display_names.get(participant).cloned();
        let event = DomainEvent::new(Self::now_unix_secs(), kind)
            .with_actor(participant.as_str(), display_name)
            .with_track(provider, source_id, title);
        self.events.publish(event);
        Ok(now_liked)
    }

    /// Replaces the current like table from `"provider:source_id"` keys to participant id lists.
    pub fn seed_track_likes(&mut self, likes: impl IntoIterator<Item = (String, Vec<String>)>) {
        self.likes.clear();
        for (key, participant_ids) in likes {
            let Some((provider, source_id)) = key.split_once(':') else {
                continue;
            };
            let provider = provider.trim();
            let source_id = source_id.trim();
            if provider.is_empty() || source_id.is_empty() {
                continue;
            }
            let likers: BTreeSet<ParticipantId> = participant_ids
                .into_iter()
                .filter(|participant| !participant.trim().is_empty())
                .map(ParticipantId::new)
                .collect();
            self.likes
                .insert((provider.to_owned(), source_id.to_owned()), likers);
        }
    }

    /// Returns all track likes as a deterministic map of `"provider:source_id"` to sorted
    /// participant id strings.
    #[must_use]
    pub fn all_track_likes(&self) -> BTreeMap<String, Vec<String>> {
        self.likes
            .iter()
            .map(|((provider, source_id), likers)| {
                (
                    format!("{provider}:{source_id}"),
                    likers
                        .iter()
                        .map(|participant| participant.as_str().to_owned())
                        .collect(),
                )
            })
            .collect()
    }

    /// Returns the number of participants who liked a track.
    #[must_use]
    pub fn like_count(&self, provider: &str, source_id: &str) -> u32 {
        let provider = provider.trim();
        let source_id = source_id.trim();
        let count = self
            .likes
            .get(&(provider.to_owned(), source_id.to_owned()))
            .map_or(0, BTreeSet::len);
        u32::try_from(count).unwrap_or(u32::MAX)
    }

    /// Returns the sorted participant identifiers that liked a track.
    #[must_use]
    pub fn track_likers(&self, provider: &str, source_id: &str) -> Vec<ParticipantId> {
        let provider = provider.trim();
        let source_id = source_id.trim();
        self.likes
            .get(&(provider.to_owned(), source_id.to_owned()))
            .map(|likers| likers.iter().cloned().collect())
            .unwrap_or_default()
    }

    fn auto_fill_host_participant(&self) -> ParticipantId {
        self.host_participant
            .clone()
            .unwrap_or_else(|| ParticipantId::new(HOST_PARTICIPANT_ID))
    }

    /// Auto-fill add/remove actions are attributed to the host identity in the audit log.
    fn record_auto_fill_added(&mut self, proposal_id: &ProposalId) {
        let participant = self.auto_fill_host_participant();
        self.audit.record(AuditEvent::ProposalSubmitted {
            participant,
            proposal: proposal_id.clone(),
        });
    }

    fn record_auto_fill_removed(&mut self, proposal_id: &ProposalId, _reason: &str) {
        let participant = self.auto_fill_host_participant();
        self.audit.record(AuditEvent::ProposalRemoved {
            participant,
            proposal: proposal_id.clone(),
        });
    }

    /// Returns whether a pending auto-fill proposal exists.
    #[must_use]
    pub fn auto_fill_pending(&self) -> Option<&AutoFillProposal> {
        self.auto_fill.as_ref()
    }

    /// Returns whether auto-fill is suppressed until the next user activity/empty transition.
    #[must_use]
    pub fn auto_fill_suppressed(&self) -> bool {
        self.auto_fill_suppressed
    }

    /// Clears the post-user-activity auto-fill suppression guard.
    pub fn clear_auto_fill_suppression(&mut self) {
        self.auto_fill_suppressed = false;
    }

    /// Returns whether any user (non-auto-fill) proposal is pending.
    #[must_use]
    pub fn has_pending_user_proposal(&self) -> bool {
        self.scheduler.total_pending() > 0
    }

    /// Adds or replaces the single pending auto-fill proposal outside the fair scheduler.
    ///
    /// Fails when a track is already playing, when user proposals are pending, or while the
    /// post-user-activity suppression guard is active. Exactly one auto-fill can exist at a time.
    pub fn set_auto_fill(
        &mut self,
        title: impl AsRef<str>,
        provider: impl AsRef<str>,
        source_id: impl AsRef<str>,
        artist: Option<&str>,
    ) -> Result<AutoFillProposal, ServiceError> {
        if self.current_playback.is_some() {
            return Err(ServiceError::AutoFillNotAllowed(
                "a track is already playing".to_owned(),
            ));
        }
        if self.has_pending_user_proposal() {
            return Err(ServiceError::AutoFillNotAllowed(
                "user proposals are pending".to_owned(),
            ));
        }
        if self.auto_fill_suppressed {
            return Err(ServiceError::AutoFillNotAllowed(
                "waiting for the next empty transition after user activity".to_owned(),
            ));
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
        let artist = artist
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .and_then(Self::sanitize_track_artist);
        if let Some(previous) = self.auto_fill.take() {
            self.record_auto_fill_removed(&previous.proposal_id, "replaced");
        }
        let proposal_id = ProposalId::new(format!("auto-fill-{}", self.next_auto_fill_seq));
        self.next_auto_fill_seq += 1;
        let round = self.scheduler.current_round_number().max(1);
        if let Some(artist) = artist.as_deref()
            && self.track_artist(provider, source_id).is_none()
        {
            self.set_track_artist(provider, source_id, artist);
        }
        let proposal = AutoFillProposal {
            proposal_id,
            title: trimmed_title.to_owned(),
            provider: provider.to_owned(),
            source_id: source_id.to_owned(),
            artist,
            round,
            created_at_secs: Self::now_unix_secs(),
        };
        let proposal_id = proposal.proposal_id.clone();
        self.auto_fill = Some(proposal.clone());
        self.auto_fill_suppressed = false;
        self.record_auto_fill_added(&proposal_id);
        Ok(proposal)
    }

    /// Removes the pending auto-fill proposal, if any.
    pub fn remove_auto_fill(&mut self, reason: &str) -> Option<AutoFillProposal> {
        let removed = self.auto_fill.take()?;
        self.record_auto_fill_removed(&removed.proposal_id, reason);
        Some(removed)
    }

    /// Host moderation: removes a pending proposal from the queue.
    ///
    /// The proposer's played count and fairness priority are unchanged, and the remaining queue is
    /// immediately re-ranked. Returns the removed proposal; fails with
    /// [`ServiceError::ProposalNotFound`] if the proposal is no longer pending.
    pub fn remove_pending_proposal(
        &mut self,
        proposal_id: &ProposalId,
    ) -> Result<Proposal, ServiceError> {
        if self
            .auto_fill
            .as_ref()
            .is_some_and(|auto| &auto.proposal_id == proposal_id)
        {
            let auto = self.auto_fill.take().expect("auto-fill checked above");
            self.auto_fill_suppressed = true;
            self.record_auto_fill_removed(&auto.proposal_id, "host_removed");
            let participant = self.auto_fill_host_participant();
            return Ok(Proposal {
                id: auto.proposal_id,
                participant,
                track: TrackRef::new(auto.provider, auto.source_id),
                submitted_seq: 0,
            });
        }
        let proposal = self
            .scheduler
            .remove_proposal(proposal_id)
            .ok_or_else(|| ServiceError::ProposalNotFound(proposal_id.clone()))?;
        self.proposal_titles.remove(proposal_id);
        self.audit.record(AuditEvent::ProposalRemoved {
            participant: proposal.participant.clone(),
            proposal: proposal_id.clone(),
        });
        Ok(proposal)
    }

    /// Starts the next logical fairness round/cycle.
    ///
    /// The returned `eligible_order` is the current dynamic priority ranking of participants
    /// with pending proposals; the scheduler grants turns by that live ranking.
    pub fn start_next_round(&mut self) -> Result<Round, ServiceError> {
        Ok(self.scheduler.start_next_round()?)
    }

    /// Expires any skip motion still attached to the current playback.
    ///
    /// An open motion is expired, audited and emits a rejected domain event with reason
    /// `expired`; an already resolved motion is simply dropped.
    fn expire_skip_motion(&mut self) {
        self.skip_requester = None;
        if let Some(mut motion) = self.skip.take() {
            let playback = motion.playback_id().clone();
            let was_open = motion.is_open();
            let _ = motion.expire();
            if was_open {
                self.audit.record(AuditEvent::MotionExpired {
                    playback: playback.clone(),
                });
                let event = self.event_with_playback_track(
                    DomainEvent::new(
                        Self::now_unix_secs(),
                        DomainEventKind::SkipVoteRejected {
                            playback_id: playback.to_string(),
                            reason: SKIP_REJECTION_REASON_EXPIRED.to_owned(),
                        },
                    ),
                    &playback,
                );
                self.events.publish(event);
            }
        }
    }

    /// Makes a granted turn the current playback with a fresh playback identifier.
    ///
    /// Starting a new playback expires any still-open skip motion from the previous track.
    fn begin_playback(&mut self, turn: &Turn) {
        self.expire_skip_motion();
        self.auto_fill_suppressed = false;
        self.next_playback_seq += 1;
        let playback_id = PlaybackId::new(format!("playback-{}", self.next_playback_seq));
        let title = self
            .proposal_titles
            .get(&turn.proposal.id)
            .cloned()
            .unwrap_or_else(|| turn.proposal.track.source_id.clone());
        let display_name = self.display_names.get(&turn.proposal.participant).cloned();
        let metadata = self.metadata_for_snapshot(
            &turn.proposal.track.provider,
            &turn.proposal.track.source_id,
        );
        self.history.push_front(PlaybackHistoryEntry {
            playback_id: playback_id.clone(),
            round: turn.round,
            participant: turn.proposal.participant.clone(),
            display_name,
            title,
            provider: turn.proposal.track.provider.clone(),
            source_id: turn.proposal.track.source_id.clone(),
            outcome: PlaybackOutcome::Playing,
            skip_yes: None,
            skip_no: None,
            skip_eligible: None,
            artist: metadata.artist,
            cached: metadata.cached,
            origin: metadata.origin,
            auto_filled: false,
        });
        self.history.truncate(MAX_PLAYBACK_HISTORY_ENTRIES);
        self.current_playback = Some(PlaybackState {
            playback_id,
            round: turn.round,
            proposal: turn.proposal.clone(),
            auto_filled: false,
        });
    }

    fn begin_auto_fill_playback(&mut self, auto: &AutoFillProposal) -> Turn {
        self.expire_skip_motion();
        self.auto_fill_suppressed = false;
        self.next_playback_seq += 1;
        let playback_id = PlaybackId::new(format!("playback-{}", self.next_playback_seq));
        let participant = self
            .host_participant
            .clone()
            .unwrap_or_else(|| ParticipantId::new(HOST_PARTICIPANT_ID));
        let display_name = self.display_names.get(&participant).cloned();
        let metadata = self.metadata_for_snapshot(&auto.provider, &auto.source_id);
        self.history.push_front(PlaybackHistoryEntry {
            playback_id: playback_id.clone(),
            round: auto.round,
            participant: participant.clone(),
            display_name,
            title: auto.title.clone(),
            provider: auto.provider.clone(),
            source_id: auto.source_id.clone(),
            outcome: PlaybackOutcome::Playing,
            skip_yes: None,
            skip_no: None,
            skip_eligible: None,
            artist: auto.artist.clone().or(metadata.artist),
            cached: metadata.cached,
            origin: metadata.origin,
            auto_filled: true,
        });
        self.history.truncate(MAX_PLAYBACK_HISTORY_ENTRIES);
        let proposal = Proposal {
            id: auto.proposal_id.clone(),
            participant: participant.clone(),
            track: TrackRef::new(auto.provider.clone(), auto.source_id.clone()),
            submitted_seq: 0,
        };
        self.proposal_titles
            .insert(auto.proposal_id.clone(), auto.title.clone());
        self.current_playback = Some(PlaybackState {
            playback_id,
            round: auto.round,
            proposal: proposal.clone(),
            auto_filled: true,
        });
        Turn {
            round: auto.round,
            participant,
            proposal,
        }
    }

    /// Grants the next turn using the dynamic priority ranking and makes it the current
    /// playback, if any proposal is pending.
    ///
    /// Works whether or not a round was explicitly started. Starting a new playback expires any
    /// still-open skip motion from the previous track and assigns a fresh playback identifier.
    pub fn next_turn(&mut self) -> Result<Option<Turn>, ServiceError> {
        let next = self.scheduler.next_turn()?;
        if let Some(turn) = &next {
            self.begin_playback(turn);
        }
        Ok(next)
    }

    /// Marks the current playback as completed normally and counts it as a played track for its
    /// proposer.
    ///
    /// Returns `true` when `playback_id` matches the current playback: the scheduler increments
    /// the proposer's played count (immediately re-ranking their remaining proposals), a
    /// [`AuditEvent::TrackCompleted`] entry is recorded, and the current playback is left in
    /// place. Returns `false` when there is no current playback or the identifier does not
    /// match. Skipped or failed playbacks must not call this method, so they never count as
    /// played.
    pub fn mark_playback_completed(
        &mut self,
        playback_id: &PlaybackId,
    ) -> Result<bool, ServiceError> {
        let Some(playback) = self.current_playback.as_ref() else {
            return Ok(false);
        };
        if &playback.playback_id != playback_id {
            return Ok(false);
        }
        let participant = playback.proposal.participant.clone();
        let auto_filled = playback.auto_filled;
        // A guest who left while their track kept playing is no longer in the scheduler, but
        // the playback itself still completes normally for history/audit coherence. Auto-filled
        // playbacks never consume or alter any participant's fairness played count.
        if !auto_filled {
            let _ = self.scheduler.record_play_completed(&participant);
        }
        self.set_history_outcome(playback_id, PlaybackOutcome::Completed);
        self.audit.record(AuditEvent::TrackCompleted {
            playback: playback_id.clone(),
            participant,
        });
        Ok(true)
    }

    fn set_history_outcome(&mut self, playback_id: &PlaybackId, outcome: PlaybackOutcome) -> bool {
        if let Some(entry) = self
            .history
            .iter_mut()
            .find(|entry| &entry.playback_id == playback_id)
        {
            entry.outcome = outcome;
            true
        } else {
            false
        }
    }

    /// Marks the playback history entry matching `playback_id` as failed.
    ///
    /// Returns `true` when an entry was found and updated. Failed playbacks never increment a
    /// proposer's completed-play count.
    pub fn mark_playback_failed(&mut self, playback_id: &PlaybackId) -> bool {
        self.set_history_outcome(playback_id, PlaybackOutcome::Failed)
    }

    /// Drives the queue automatically without external `start_next_round` / `next_turn` calls.
    ///
    /// Pops the highest-priority pending proposal from the dynamically ranked fair queue,
    /// expires any still-open skip motion from the previous track, and makes the granted turn
    /// the current playback with a fresh playback identifier. Turn/cycle numbers stay
    /// monotonic. When nothing is pending, expires any open skip motion, clears the current
    /// playback and returns `Ok(None)` so the controller knows the party is idle.
    ///
    /// Popping a proposal into playback does not count it as played; playback completion is
    /// recorded separately through [`PartyService::mark_playback_completed`].
    pub fn auto_advance(&mut self) -> Result<Option<Turn>, ServiceError> {
        match self.scheduler.next_turn()? {
            Some(turn) => {
                if let Some(auto) = self.auto_fill.take() {
                    self.record_auto_fill_removed(&auto.proposal_id, "user_proposal_promoted");
                }
                self.begin_playback(&turn);
                Ok(Some(turn))
            }
            None => {
                if let Some(auto) = self.auto_fill.take() {
                    let turn = self.begin_auto_fill_playback(&auto);
                    return Ok(Some(turn));
                }
                self.expire_skip_motion();
                self.current_playback = None;
                Ok(None)
            }
        }
    }

    /// Opens a skip motion for the current playback immediately (no grace period).
    ///
    /// `elapsed_secs` is supplied by the caller (playback engine in the real app, a test or
    /// demo value in the console UI).
    pub fn open_skip_motion(&mut self, elapsed_secs: f64) -> Result<(), ServiceError> {
        self.open_skip_motion_for(elapsed_secs, None)
    }

    fn open_skip_motion_for(
        &mut self,
        elapsed_secs: f64,
        requester: Option<&ParticipantId>,
    ) -> Result<(), ServiceError> {
        let playback_id = self
            .current_playback
            .as_ref()
            .map(|playback| playback.playback_id.clone())
            .ok_or(ServiceError::NoCurrentPlayback)?;
        if self.skip.as_ref().is_some_and(SkipMotion::is_open) {
            return Err(ServiceError::MotionAlreadyOpen);
        }
        let eligible_voters = self.eligible_voter_set();
        if let Some(requester) = requester
            && !eligible_voters.contains(requester)
        {
            return Err(ServiceError::Vote(VoteError::IneligibleVoter(
                requester.clone(),
            )));
        }
        let motion = SkipMotion::open(
            playback_id.clone(),
            elapsed_secs,
            None,
            eligible_voters,
            GraceWindow::default(),
        )?;
        let skip_requester = requester.map(|participant| SkipRequester {
            participant: participant.clone(),
            display_name: self.display_names.get(participant).cloned(),
        });
        let eligible_voters = motion.eligible_count();
        self.audit.record(AuditEvent::VoteOpened {
            playback: playback_id.clone(),
            eligible_voters,
        });
        self.skip = Some(motion);
        self.skip_requester = skip_requester.clone();
        let mut event = DomainEvent::new(
            Self::now_unix_secs(),
            DomainEventKind::SkipVoteOpened {
                playback_id: playback_id.to_string(),
                eligible_voters: u32::try_from(eligible_voters).unwrap_or(u32::MAX),
            },
        );
        if let Some(requester) = skip_requester {
            event = event.with_actor(requester.participant.as_str(), requester.display_name);
        }
        let event = self.event_with_playback_track(event, &playback_id);
        self.events.publish(event);
        Ok(())
    }

    /// Requests a skip vote as an approved participant, mirroring the guest `request_skip` flow.
    ///
    /// - If no motion exists for the current playback, opens one using `elapsed_secs` (the
    ///   grace period is disabled, so it opens immediately), records the requester for client
    ///   notifications and casts a `Yes` ballot for `voter`.
    /// - If an open motion exists for the current playback, casts `voter`'s `Yes` ballot.
    /// - If the motion for the current playback is already closed, returns
    ///   [`ServiceError::SkipVoteClosed`] without reopening it.
    pub fn request_skip_vote(
        &mut self,
        voter: &ParticipantId,
        elapsed_secs: f64,
    ) -> Result<VoteOutcome, ServiceError> {
        if !self.lobby.is_approved(voter) {
            return Err(ServiceError::NotApproved(voter.clone()));
        }
        if !self.participant_reachable(voter) {
            return Err(ServiceError::Vote(VoteError::IneligibleVoter(
                voter.clone(),
            )));
        }
        let playback_id = self
            .current_playback
            .as_ref()
            .map(|playback| playback.playback_id.clone())
            .ok_or(ServiceError::NoCurrentPlayback)?;
        if let Some(motion) = self
            .skip
            .as_ref()
            .filter(|motion| motion.playback_id() == &playback_id)
        {
            if !motion.is_open() {
                return Err(ServiceError::SkipVoteClosed(motion.outcome()));
            }
        } else {
            self.open_skip_motion_for(elapsed_secs, Some(voter))?;
        }
        self.cast_vote(voter, SkipVoteChoice::Yes)
    }

    /// Casts a final skip-vote ballot for an approved participant.
    ///
    /// Kicked participants are no longer approved members and are rejected here even if they
    /// were part of the voter snapshot of an already-open motion.
    pub fn cast_vote(
        &mut self,
        voter: &ParticipantId,
        choice: SkipVoteChoice,
    ) -> Result<VoteOutcome, ServiceError> {
        if !self.lobby.is_approved(voter) {
            return Err(ServiceError::NotApproved(voter.clone()));
        }
        let playback = self
            .current_playback
            .as_ref()
            .map(|playback| playback.playback_id.clone())
            .ok_or(ServiceError::NoCurrentPlayback)?;
        let (outcome, yes_votes, no_votes, eligible_voters) = {
            let motion = self.skip.as_mut().ok_or(ServiceError::NoActiveMotion)?;
            if motion.playback_id() != &playback {
                return Err(ServiceError::NoActiveMotion);
            }
            let outcome = motion.cast_vote(voter, choice)?;
            (
                outcome,
                motion.yes_votes(),
                motion.no_votes(),
                motion.eligible_count(),
            )
        };
        self.audit.record(AuditEvent::VoteCast {
            playback: playback.clone(),
            voter: voter.clone(),
            choice,
        });
        if matches!(outcome, VoteOutcome::Passed | VoteOutcome::Rejected) {
            self.finish_skip_resolution(
                &playback,
                outcome,
                yes_votes,
                no_votes,
                eligible_voters,
                Some(voter),
            );
        }
        Ok(outcome)
    }

    /// Ends the current playback after its skip motion passed, without recording a host override.
    ///
    /// The vote resolution has already been audited by [`PartyService::cast_vote`]; this clears
    /// the resolved motion and the current playback so the playback controller can advance.
    pub fn consume_passed_skip(&mut self) -> Result<(), ServiceError> {
        let playback = self
            .current_playback
            .as_ref()
            .map(|playback| playback.playback_id.clone())
            .ok_or(ServiceError::NoCurrentPlayback)?;
        let Some(motion) = self.skip.as_ref() else {
            return Err(ServiceError::NoActiveMotion);
        };
        if motion.playback_id() != &playback
            || motion.is_open()
            || motion.outcome() != VoteOutcome::Passed
        {
            return Err(ServiceError::NoActiveMotion);
        }
        let skip_yes = u32::try_from(motion.yes_votes()).unwrap_or(u32::MAX);
        let skip_no = u32::try_from(motion.no_votes()).unwrap_or(u32::MAX);
        let skip_eligible = u32::try_from(motion.eligible_count()).unwrap_or(u32::MAX);
        if let Some(entry) = self
            .history
            .iter_mut()
            .find(|entry| entry.playback_id == playback)
        {
            entry.outcome = PlaybackOutcome::SkippedByVote;
            entry.skip_yes = Some(skip_yes);
            entry.skip_no = Some(skip_no);
            entry.skip_eligible = Some(skip_eligible);
        }
        self.skip = None;
        self.skip_requester = None;
        self.current_playback = None;
        Ok(())
    }

    /// Host override: ends the current playback immediately (the UI/playback layer applies the
    /// fade-out) and expires any open skip motion.
    pub fn host_skip_current(&mut self) -> Result<(), ServiceError> {
        let Some(playback_id) = self
            .current_playback
            .as_ref()
            .map(|playback| playback.playback_id.clone())
        else {
            return Err(ServiceError::NoCurrentPlayback);
        };
        self.expire_skip_motion();
        self.audit.record(AuditEvent::HostOverride {
            action: HostOverride::SkipCurrent,
        });
        self.set_history_outcome(&playback_id, PlaybackOutcome::SkippedByHost);
        self.current_playback = None;
        Ok(())
    }

    /// Host moderation: removes an approved participant from the party.
    ///
    /// The participant is removed from the lobby, the scheduler rotation and pending queues, and
    /// the display-name table; the action is recorded as [`HostOverride::Kick`] in the audit log.
    /// If the participant owns the current playback, any open skip motion expires (and is audited)
    /// and the current playback is cleared.
    ///
    /// An already-open skip motion keeps its voter eligibility snapshot unchanged; however the
    /// kicked participant is no longer approved, so [`PartyService::cast_vote`] rejects their
    /// ballot. The reserved Host participant cannot be kicked and is rejected with
    /// [`ServiceError::NotApproved`]. Returns [`ServiceError::NotApproved`] if the participant
    /// is not an approved member.
    pub fn kick_participant(&mut self, participant: &ParticipantId) -> Result<(), ServiceError> {
        let request = self.remove_approved_member(participant)?;
        self.audit.record(AuditEvent::HostOverride {
            action: HostOverride::Kick {
                participant: participant.clone(),
            },
        });
        self.clear_current_playback_if_owned_by(participant);
        self.publish_participant_event(
            DomainEventKind::GuestRemoved {
                reason: REMOVAL_REASON_HOST_REMOVED.to_owned(),
            },
            participant,
            Some(request.display_name),
        );
        if self.skip.as_ref().is_some_and(SkipMotion::is_open) {
            self.prune_skip_voter(participant);
        }
        Ok(())
    }

    /// Removes an approved non-host participant from the room after an explicit guest leave.
    ///
    /// The participant leaves the lobby/member list, but their scheduler slot and pending
    /// proposals are preserved so their music stays in Up next. Current playback continues if
    /// the departing guest owned it; only host moderation clears playback. The display-name
    /// entry is kept for pending/history labels, any open skip motion keeps its remaining
    /// voters, no host-kick audit entry is recorded, and a [`DomainEventKind::GuestQuit`] event
    /// is emitted. The reserved host and non-members are rejected with
    /// [`ServiceError::NotApproved`].
    pub fn leave_participant(&mut self, participant: &ParticipantId) -> Result<(), ServiceError> {
        if self
            .host_participant
            .as_ref()
            .is_some_and(|host| host == participant)
            || !self.lobby.is_approved(participant)
        {
            return Err(ServiceError::NotApproved(participant.clone()));
        }
        let request = self
            .lobby
            .remove_approved(participant)
            .map_err(ServiceError::from)?;
        self.publish_participant_event(
            DomainEventKind::GuestQuit,
            participant,
            Some(request.display_name),
        );
        if self.skip.as_ref().is_some_and(SkipMotion::is_open) {
            self.prune_skip_voter(participant);
        }
        Ok(())
    }

    /// Removes an approved non-host participant after their offline grace period expired.
    ///
    /// Performs the same membership and scheduler cleanup as an explicit leave without
    /// stopping current playback or recording a host-kick audit entry, and emits
    /// [`DomainEventKind::GuestRemoved`] with reason
    /// [`REMOVAL_REASON_OFFLINE_GRACE_EXPIRED`]. The reserved host and non-members are rejected
    /// with [`ServiceError::NotApproved`].
    pub fn remove_offline_participant(
        &mut self,
        participant: &ParticipantId,
    ) -> Result<(), ServiceError> {
        let request = self.remove_approved_member(participant)?;
        self.publish_participant_event(
            DomainEventKind::GuestRemoved {
                reason: REMOVAL_REASON_OFFLINE_GRACE_EXPIRED.to_owned(),
            },
            participant,
            Some(request.display_name),
        );
        if self.skip.as_ref().is_some_and(SkipMotion::is_open) {
            self.prune_skip_voter(participant);
        }
        Ok(())
    }

    fn remove_approved_member(
        &mut self,
        participant: &ParticipantId,
    ) -> Result<JoinRequest, ServiceError> {
        if self
            .host_participant
            .as_ref()
            .is_some_and(|host| host == participant)
            || !self.lobby.is_approved(participant)
        {
            return Err(ServiceError::NotApproved(participant.clone()));
        }
        let request = self.lobby.remove_approved(participant)?;
        self.scheduler.remove_participant(participant);
        self.display_names.remove(participant);
        Ok(request)
    }

    fn clear_current_playback_if_owned_by(&mut self, participant: &ParticipantId) {
        if self
            .current_playback
            .as_ref()
            .is_some_and(|playback| &playback.proposal.participant == participant)
        {
            let playback_id = self
                .current_playback
                .as_ref()
                .map(|playback| playback.playback_id.clone());
            self.expire_skip_motion();
            if let Some(playback_id) = playback_id {
                self.set_history_outcome(&playback_id, PlaybackOutcome::SkippedByHost);
            }
            self.current_playback = None;
        }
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
            .map(|request| {
                let is_host = self.host_participant.as_ref() == Some(&request.participant);
                let display_name = if is_host {
                    self.display_names
                        .get(&request.participant)
                        .cloned()
                        .unwrap_or_else(|| request.display_name.clone())
                } else {
                    request.display_name.clone()
                };
                MemberView {
                    participant: request.participant.clone(),
                    display_name,
                    pending_count: self
                        .scheduler
                        .pending_count(&request.participant)
                        .unwrap_or(0),
                    played_count: self
                        .scheduler
                        .played_count(&request.participant)
                        .unwrap_or(0),
                    is_host,
                }
            })
            .collect();

        let mut pending_proposals: Vec<PendingProposalView> = self
            .scheduler
            .ranked_pending_with_round()
            .into_iter()
            .map(|(round_number, proposal)| {
                let display_name = self
                    .display_names
                    .get(&proposal.participant)
                    .cloned()
                    .unwrap_or_default();
                let title = self
                    .proposal_titles
                    .get(&proposal.id)
                    .cloned()
                    .unwrap_or_else(|| proposal.track.source_id.clone());
                let features = self.scheduler.proposal_features(&proposal.id).or_else(|| {
                    self.track_features.get(&(
                        proposal.track.provider.clone(),
                        proposal.track.source_id.clone(),
                    ))
                });
                let metadata =
                    self.metadata_for_snapshot(&proposal.track.provider, &proposal.track.source_id);
                PendingProposalView {
                    played_count: self
                        .scheduler
                        .played_count(&proposal.participant)
                        .unwrap_or(0),
                    participant: proposal.participant.clone(),
                    display_name,
                    proposal_id: proposal.id.clone(),
                    title,
                    submitted_seq: proposal.submitted_seq,
                    provider: proposal.track.provider.clone(),
                    source_id: proposal.track.source_id.clone(),
                    round: round_number,
                    bpm: features.and_then(|features| features.bpm),
                    style_tags: features
                        .map(|features| features.style_tags.clone())
                        .unwrap_or_default(),
                    analysis_confidence: features.map_or(0.0, |features| features.confidence),
                    artist: metadata.artist,
                    cached: metadata.cached,
                    origin: metadata.origin,
                    auto_filled: false,
                }
            })
            .collect();
        if let Some(auto) = self.auto_fill.as_ref() {
            let participant = self
                .host_participant
                .clone()
                .unwrap_or_else(|| ParticipantId::new(HOST_PARTICIPANT_ID));
            let display_name = self
                .display_names
                .get(&participant)
                .cloned()
                .unwrap_or_else(default_host_label);
            let features = self
                .track_features
                .get(&(auto.provider.clone(), auto.source_id.clone()));
            let metadata = self.metadata_for_snapshot(&auto.provider, &auto.source_id);
            pending_proposals.push(PendingProposalView {
                played_count: self.scheduler.played_count(&participant).unwrap_or(0),
                participant,
                display_name,
                proposal_id: auto.proposal_id.clone(),
                title: auto.title.clone(),
                submitted_seq: u64::MAX,
                provider: auto.provider.clone(),
                source_id: auto.source_id.clone(),
                round: auto.round,
                bpm: features.and_then(|features| features.bpm),
                style_tags: features
                    .map(|features| features.style_tags.clone())
                    .unwrap_or_default(),
                analysis_confidence: features.map_or(0.0, |features| features.confidence),
                artist: auto.artist.clone().or(metadata.artist),
                cached: metadata.cached,
                origin: metadata.origin,
                auto_filled: true,
            });
        }

        let current_round = self.scheduler.current_round().cloned();
        let current_playback = self.current_playback.as_ref().map(|playback| {
            let provider = playback.proposal.track.provider.clone();
            let source_id = playback.proposal.track.source_id.clone();
            let liked_by: Vec<String> = self
                .track_likers(&provider, &source_id)
                .into_iter()
                .map(|participant| participant.as_str().to_owned())
                .collect();
            let like_count = u32::try_from(liked_by.len()).unwrap_or(u32::MAX);
            let metadata = self.metadata_for_snapshot(&provider, &source_id);
            PlaybackView {
                playback_id: playback.playback_id.clone(),
                round: playback.round,
                participant: playback.proposal.participant.clone(),
                display_name: self
                    .display_names
                    .get(&playback.proposal.participant)
                    .cloned()
                    .or_else(|| {
                        self.history
                            .iter()
                            .find(|entry| entry.playback_id == playback.playback_id)
                            .and_then(|entry| entry.display_name.clone())
                    }),
                title: self
                    .proposal_titles
                    .get(&playback.proposal.id)
                    .cloned()
                    .unwrap_or_else(|| playback.proposal.track.source_id.clone()),
                provider,
                source_id,
                played_count: self
                    .scheduler
                    .played_count(&playback.proposal.participant)
                    .unwrap_or(0),
                like_count,
                liked_by,
                artist: metadata.artist,
                cached: metadata.cached,
                origin: metadata.origin,
                auto_filled: playback.auto_filled,
            }
        });
        let skip = self.skip.as_ref().map(|motion| SkipView {
            playback_id: motion.playback_id().clone(),
            outcome: motion.outcome(),
            eligible_voters: motion.eligible_count(),
            eligible_participants: motion
                .eligible_voter_ids()
                .into_iter()
                .map(|participant| participant.as_str().to_owned())
                .collect(),
            yes_votes: motion.yes_votes(),
            no_votes: motion.no_votes(),
            votes_cast: motion.votes_cast(),
            open: motion.is_open(),
            host_vote: self
                .host_participant
                .as_ref()
                .and_then(|host| motion.vote_of(host)),
            requested_by: self
                .skip_requester
                .as_ref()
                .map(|requester| requester.participant.as_str().to_owned()),
            requested_by_name: self
                .skip_requester
                .as_ref()
                .and_then(|requester| requester.display_name.clone()),
        });

        PartySnapshot {
            party_name: self.party_name.clone(),
            join_policy: self.lobby.policy(),
            pending_joins,
            members,
            pending_proposals,
            current_round,
            current_playback,
            history: self
                .history
                .iter()
                .map(|entry| {
                    let metadata = self.metadata_for_snapshot(&entry.provider, &entry.source_id);
                    PlaybackHistoryEntry {
                        artist: metadata.artist,
                        cached: metadata.cached,
                        origin: metadata.origin,
                        ..(*entry).clone()
                    }
                })
                .collect(),
            skip,
            audit: self.audit.entries().to_vec(),
            host_label: DEFAULT_HOST_LABEL.to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};

    use party_core::events::{EventActor, EventTrack};

    use super::*;

    type CapturedEvents = Arc<Mutex<Vec<DomainEvent>>>;

    fn approved_service(names: &[&str]) -> PartyService {
        let mut service = PartyService::new_with_policy("Test Party", JoinPolicy::ApprovalRequired);
        for name in names {
            let join = service.request_join(*name).expect("request");
            service.approve_join(&join.participant).expect("approve");
        }
        service
    }

    fn recording_service(
        name: &str,
        policy: JoinPolicy,
    ) -> (PartyService, Arc<EventBus>, CapturedEvents) {
        let bus = Arc::new(EventBus::new());
        let captured = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&captured);
        bus.subscribe(move |event| {
            sink.lock().expect("events lock").push(event.clone());
        });
        let service = PartyService::new_with_policy_and_events(name, policy, Arc::clone(&bus));
        (service, bus, captured)
    }

    fn take_events(captured: &CapturedEvents) -> Vec<DomainEvent> {
        std::mem::take(&mut *captured.lock().expect("events lock"))
    }

    #[test]
    fn join_requests_require_approval_and_names_are_unique() {
        let mut service = PartyService::new_with_policy("Friday", JoinPolicy::ApprovalRequired);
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
    fn open_lobby_is_default_and_admits_immediately() {
        let mut service = PartyService::new("Open Party");
        assert_eq!(service.join_policy(), JoinPolicy::Open);
        let join = service.request_join("Alice").expect("join");
        assert_eq!(join.outcome, JoinOutcome::Admitted);
        let snapshot = service.snapshot();
        assert_eq!(snapshot.join_policy, JoinPolicy::Open);
        assert_eq!(snapshot.members.len(), 1);
        assert_eq!(snapshot.current_playback, None);

        // An admitted guest can propose immediately without host approval.
        let proposal = service
            .submit_proposal(&join.participant, "First track")
            .expect("proposal");
        assert_eq!(proposal.participant, join.participant);
        assert_eq!(service.snapshot().pending_proposals.len(), 1);
    }

    #[test]
    fn new_with_policy_supports_approval_and_closed_lobbies() {
        let mut approval =
            PartyService::new_with_policy("Approval Party", JoinPolicy::ApprovalRequired);
        assert_eq!(approval.join_policy(), JoinPolicy::ApprovalRequired);
        let join = approval.request_join("Alice").expect("request");
        assert_eq!(join.outcome, JoinOutcome::Pending);
        assert!(matches!(
            approval
                .submit_proposal(&join.participant, "Too early")
                .unwrap_err(),
            ServiceError::NotApproved(_)
        ));
        approval.approve_join(&join.participant).expect("approve");
        approval
            .submit_proposal(&join.participant, "Now allowed")
            .expect("proposal");

        let mut closed = PartyService::new_with_policy("Closed Party", JoinPolicy::Closed);
        assert_eq!(closed.join_policy(), JoinPolicy::Closed);
        assert!(matches!(
            closed.request_join("Bob").unwrap_err(),
            ServiceError::Lobby(LobbyError::LobbyClosed)
        ));
    }

    #[test]
    fn proposals_flow_through_rounds_and_re_rank_after_completion() {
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
        let titles: Vec<&str> = snapshot
            .pending_proposals
            .iter()
            .map(|proposal| proposal.title.as_str())
            .collect();
        assert_eq!(titles, vec!["Track A1", "Track B1", "Track A2"]);
        assert!(snapshot.pending_proposals.iter().all(|proposal| {
            proposal.provider == "manual"
                && proposal.played_count == 0
                && proposal.source_id == proposal.title
        }));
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

        let playback_id = snapshot
            .current_playback
            .as_ref()
            .unwrap()
            .playback_id
            .clone();
        assert!(service.mark_playback_completed(&playback_id).unwrap());
        let snapshot = service.snapshot();
        // Completion does not clear the current playback, increments the count and re-ranks.
        assert_eq!(
            snapshot
                .current_playback
                .as_ref()
                .expect("playback stays current")
                .playback_id,
            playback_id
        );
        assert_eq!(
            snapshot
                .current_playback
                .as_ref()
                .expect("playback")
                .played_count,
            1
        );
        let alice_member = snapshot
            .members
            .iter()
            .find(|member| member.participant == ids[0])
            .expect("alice member");
        assert_eq!(alice_member.played_count, 1);
        let titles: Vec<&str> = snapshot
            .pending_proposals
            .iter()
            .map(|proposal| proposal.title.as_str())
            .collect();
        assert_eq!(titles, vec!["Track B1", "Track A2"]);
        assert_eq!(
            snapshot
                .pending_proposals
                .iter()
                .map(|proposal| (proposal.title.as_str(), proposal.played_count))
                .collect::<Vec<_>>(),
            vec![("Track B1", 0), ("Track A2", 1)]
        );
        assert_eq!(
            snapshot.current_round.expect("live round").eligible_order,
            vec![ids[0].clone(), ids[1].clone()]
        );

        let second = service.next_turn().expect("turn").expect("second turn");
        assert_eq!(second.proposal.track.source_id, "Track B1");
        let second_playback = service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;
        assert!(service.mark_playback_completed(&second_playback).unwrap());

        let third = service.next_turn().expect("turn").expect("third turn");
        assert_eq!(third.participant, ids[0]);
        assert_eq!(third.proposal.track.source_id, "Track A2");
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
    fn skip_vote_opens_immediately_and_requires_strict_majority() {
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

        service
            .open_skip_motion(0.0)
            .expect("motion opens immediately at elapsed zero");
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
    fn request_skip_vote_opens_casts_host_yes_and_rejects_closed_or_duplicate() {
        let mut service = PartyService::new("Host Skip Party");
        let host = service.ensure_host_member("Host").expect("host");
        let alice = service.request_join("Alice").expect("join").participant;
        service.submit_proposal(&host, "Track A").expect("proposal");
        service.auto_advance().expect("advance").expect("turn");

        // Host is an ordinary voter: 1 yes out of 2 eligible does not pass yet, and voting
        // opens immediately at elapsed zero.
        assert_eq!(
            service.request_skip_vote(&host, 0.0).expect("vote"),
            VoteOutcome::Open
        );
        let skip = service.snapshot().skip.expect("skip view");
        assert!(skip.open);
        assert_eq!(skip.yes_votes, 1);
        assert_eq!(skip.eligible_voters, 2);
        assert_eq!(skip.host_vote, Some(SkipVoteChoice::Yes));
        assert_eq!(skip.requested_by.as_deref(), Some(host.as_str()));
        assert_eq!(skip.requested_by_name.as_deref(), Some("Host"));

        let duplicate = service.request_skip_vote(&host, 60.0).unwrap_err();
        assert!(matches!(
            duplicate,
            ServiceError::Vote(VoteError::AlreadyVoted(_))
        ));
        assert_eq!(
            service
                .cast_vote(&alice, SkipVoteChoice::Yes)
                .expect("alice vote"),
            VoteOutcome::Passed
        );
        let closed = service.request_skip_vote(&host, 60.0).unwrap_err();
        assert!(matches!(
            closed,
            ServiceError::SkipVoteClosed(VoteOutcome::Passed)
        ));
        assert_eq!(
            service.snapshot().skip.expect("skip view").outcome,
            VoteOutcome::Passed
        );

        // The passed motion is consumed without a host override audit entry.
        service.consume_passed_skip().expect("consume passed");
        let audit = serde_json::to_string(&service.snapshot().audit).unwrap();
        assert!(!audit.contains("host_override"));
    }

    #[test]
    fn request_skip_vote_rejects_closed_without_host_ballot_and_solo_host_passes() {
        let mut service = PartyService::new("Closed Skip Party");
        let host = service.ensure_host_member("Host").expect("host");
        let alice = service.request_join("Alice").expect("join").participant;
        let bob = service.request_join("Bob").expect("join").participant;
        service
            .submit_proposal(&alice, "Track B")
            .expect("proposal");
        service.auto_advance().expect("advance").expect("turn");

        assert_eq!(
            service.request_skip_vote(&alice, 60.0).expect("alice"),
            VoteOutcome::Open
        );
        assert_eq!(
            service.request_skip_vote(&bob, 60.0).expect("bob"),
            VoteOutcome::Passed
        );
        let closed = service.request_skip_vote(&host, 60.0).unwrap_err();
        assert!(matches!(
            closed,
            ServiceError::SkipVoteClosed(VoteOutcome::Passed)
        ));
        assert_eq!(service.snapshot().skip.expect("skip view").host_vote, None);

        // With only the host eligible, the ordinary strict-majority rule passes immediately.
        let mut solo = PartyService::new("Solo Host Party");
        let solo_host = solo.ensure_host_member("Host").expect("host");
        solo.submit_proposal(&solo_host, "Solo").expect("proposal");
        solo.auto_advance().expect("advance").expect("turn");
        assert_eq!(
            solo.request_skip_vote(&solo_host, 60.0).expect("solo vote"),
            VoteOutcome::Passed
        );
        let skip = solo.snapshot().skip.expect("skip view");
        assert_eq!(skip.host_vote, Some(SkipVoteChoice::Yes));
        assert!(!skip.open);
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

    #[test]
    fn next_pending_track_and_peek_follow_dynamic_priority() {
        let mut service = PartyService::new("Prefetch Party");
        assert_eq!(service.next_pending_track(), None);
        assert_eq!(service.peek_next_turn(), None);
        let alice = service.request_join("Alice").expect("join").participant;
        let bob = service.request_join("Bob").expect("join").participant;
        service
            .submit_external_proposal(&alice, "First", "youtube", "video-a")
            .expect("proposal");
        service
            .submit_external_proposal(&bob, "Second", "soundcloud", "12345")
            .expect("proposal");
        // Submission order defines the FIFO order inside round 1 without analysis features.
        assert_eq!(
            service
                .peek_next_turn()
                .map(|proposal| proposal.track.source_id),
            Some("video-a".to_owned())
        );
        assert_eq!(
            service.next_pending_track(),
            Some(("youtube".to_owned(), "video-a".to_owned()))
        );
        let first = service.auto_advance().expect("advance").expect("turn");
        assert_eq!(first.participant, alice);
        let first_playback = service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;
        assert!(service.mark_playback_completed(&first_playback).unwrap());
        assert_eq!(
            service.next_pending_track(),
            Some(("soundcloud".to_owned(), "12345".to_owned()))
        );
        let second = service.auto_advance().expect("advance").expect("turn");
        assert_eq!(second.participant, bob);
        let second_playback = service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;
        assert!(service.mark_playback_completed(&second_playback).unwrap());
        assert_eq!(service.next_pending_track(), None);

        // Alice and Bob both have one play; a newcomer with zero plays jumps ahead.
        let carol = service.request_join("Carol").expect("join").participant;
        service
            .submit_external_proposal(&carol, "Third", "youtube", "video-c")
            .expect("proposal");
        service
            .submit_external_proposal(&alice, "Fourth", "youtube", "video-d")
            .expect("proposal");
        assert_eq!(
            service
                .peek_next_turn()
                .map(|proposal| proposal.participant),
            Some(carol.clone())
        );
        assert_eq!(
            service.next_pending_track(),
            Some(("youtube".to_owned(), "video-c".to_owned()))
        );
    }

    #[test]
    fn consume_passed_skip_clears_playback_without_host_override() {
        let mut service = PartyService::new("Skip Party");
        let alice = service.request_join("Alice").expect("join");
        service
            .submit_proposal(&alice.participant, "Track A")
            .expect("proposal");
        service.auto_advance().expect("turn").expect("first turn");
        service.open_skip_motion(60.0).expect("open skip");
        assert!(matches!(
            service.consume_passed_skip().unwrap_err(),
            ServiceError::NoActiveMotion
        ));
        assert_eq!(
            service
                .cast_vote(&alice.participant, SkipVoteChoice::Yes)
                .expect("vote"),
            VoteOutcome::Passed
        );
        service.consume_passed_skip().expect("consume passed skip");
        let snapshot = service.snapshot();
        assert!(snapshot.current_playback.is_none());
        assert!(snapshot.skip.is_none());
        let audit = serde_json::to_string(&snapshot.audit).unwrap();
        assert!(!audit.contains("host_override"));
    }

    #[test]
    fn auto_advance_auto_starts_first_turn() {
        let mut service = PartyService::new("Auto Party");
        let alice = service.request_join("Alice").expect("join");
        assert_eq!(alice.outcome, JoinOutcome::Admitted);
        service
            .submit_proposal(&alice.participant, "Track A")
            .expect("proposal");

        let turn = service
            .auto_advance()
            .expect("advance")
            .expect("first turn");
        assert_eq!(turn.round, 1);
        assert_eq!(turn.participant, alice.participant);
        assert_eq!(turn.proposal.track.source_id, "Track A");

        let snapshot = service.snapshot();
        let playback = snapshot.current_playback.expect("current playback");
        assert_eq!(playback.title, "Track A");
        assert_eq!(playback.display_name.as_deref(), Some("Alice"));
        assert_eq!(playback.round, 1);
        assert_eq!(playback.played_count, 0);
        assert!(snapshot.pending_proposals.is_empty());
        assert!(snapshot.current_round.is_none());
    }

    #[test]
    fn auto_advance_re_ranks_dynamically_after_completions_and_clears_when_idle() {
        let mut service = PartyService::new("Auto Party");
        let alice = service.request_join("Alice").expect("join").participant;
        let bob = service.request_join("Bob").expect("join").participant;
        service.submit_proposal(&alice, "A1").expect("proposal");
        service.submit_proposal(&alice, "A2").expect("proposal");
        service.submit_proposal(&bob, "B1").expect("proposal");
        service.submit_proposal(&bob, "B2").expect("proposal");

        let first = service
            .auto_advance()
            .expect("advance")
            .expect("first turn");
        assert_eq!((first.round, first.participant.clone()), (1, alice.clone()));
        assert_eq!(first.proposal.track.source_id, "A1");
        let first_playback = service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;
        // Until completion is recorded, Alice's remaining A2 still shares her priority.
        assert_eq!(
            service
                .peek_next_turn()
                .map(|proposal| proposal.track.source_id),
            Some("B1".to_owned())
        );
        assert!(service.mark_playback_completed(&first_playback).unwrap());
        assert_eq!(
            service
                .peek_next_turn()
                .map(|proposal| proposal.track.source_id),
            Some("B1".to_owned())
        );

        let second = service
            .auto_advance()
            .expect("advance")
            .expect("second turn");
        assert_eq!((second.round, second.participant.clone()), (1, bob.clone()));
        assert_eq!(second.proposal.track.source_id, "B1");
        let second_playback = service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;
        assert_ne!(first_playback, second_playback);
        assert!(service.mark_playback_completed(&second_playback).unwrap());

        // Both have one completed play; Alice completed earlier so she is least recently played.
        let third = service
            .auto_advance()
            .expect("advance")
            .expect("third turn");
        assert_eq!((third.round, third.participant.clone()), (2, alice.clone()));
        assert_eq!(third.proposal.track.source_id, "A2");
        let third_playback = service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;
        assert_ne!(second_playback, third_playback);
        assert!(service.mark_playback_completed(&third_playback).unwrap());

        // Alice now has 2 plays against Bob's 1, so Bob's remaining B2 goes next.
        let fourth = service
            .auto_advance()
            .expect("advance")
            .expect("fourth turn");
        assert_eq!((fourth.round, fourth.participant.clone()), (2, bob.clone()));
        assert_eq!(fourth.proposal.track.source_id, "B2");
        let fourth_playback = service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;
        assert!(service.mark_playback_completed(&fourth_playback).unwrap());

        let snapshot = service.snapshot();
        assert_eq!(
            snapshot
                .members
                .iter()
                .map(|member| (member.display_name.as_str(), member.played_count))
                .collect::<Vec<_>>(),
            vec![("Alice", 2), ("Bob", 2)]
        );
        assert!(snapshot.pending_proposals.is_empty());
        assert!(snapshot.current_round.is_none());

        assert!(service.auto_advance().expect("advance").is_none());
        let snapshot = service.snapshot();
        assert_eq!(snapshot.current_playback, None);
        assert_eq!(snapshot.current_round, None);
        assert!(snapshot.pending_proposals.is_empty());
        assert!(service.auto_advance().expect("advance").is_none());
    }

    #[test]
    fn auto_advance_returns_none_when_empty() {
        let mut service = PartyService::new("Empty Party");
        assert!(service.auto_advance().expect("advance").is_none());
        let snapshot = service.snapshot();
        assert_eq!(snapshot.current_playback, None);
        assert_eq!(snapshot.current_round, None);
        assert_eq!(snapshot.skip, None);

        let alice = service.request_join("Alice").expect("join").participant;
        assert!(service.auto_advance().expect("advance").is_none());
        assert_eq!(service.snapshot().current_playback, None);
        assert_eq!(
            service
                .submit_proposal(&alice, "Track")
                .expect("proposal")
                .participant,
            alice
        );
    }

    #[test]
    fn auto_advance_expires_open_skip_motion_on_next_turn() {
        let mut service = PartyService::new("Auto Skip Party");
        let alice = service.request_join("Alice").expect("join").participant;
        let bob = service.request_join("Bob").expect("join").participant;
        service.submit_proposal(&alice, "A").expect("proposal");
        service.submit_proposal(&bob, "B").expect("proposal");

        service
            .auto_advance()
            .expect("advance")
            .expect("first turn");
        let first_playback = service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;
        service.open_skip_motion(60.0).expect("motion opens");
        service
            .cast_vote(&alice, SkipVoteChoice::Yes)
            .expect("vote");

        let next = service
            .auto_advance()
            .expect("advance")
            .expect("second turn");
        assert_eq!(next.participant, bob);
        let snapshot = service.snapshot();
        assert!(snapshot.skip.is_none());
        assert_ne!(
            snapshot.current_playback.expect("playback").playback_id,
            first_playback
        );
        assert!(snapshot.audit.iter().any(|entry| matches!(
            &entry.event,
            AuditEvent::MotionExpired { playback } if playback == &first_playback
        )));
    }

    #[test]
    fn auto_advance_idle_expires_open_skip_and_clears_playback() {
        let mut service = PartyService::new("Auto Idle Party");
        let alice = service.request_join("Alice").expect("join").participant;
        service
            .submit_proposal(&alice, "Only track")
            .expect("proposal");
        service
            .auto_advance()
            .expect("advance")
            .expect("first turn");
        let playback = service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;
        service.open_skip_motion(60.0).expect("motion opens");
        assert!(service.snapshot().skip.expect("skip view").open);

        assert!(service.auto_advance().expect("advance").is_none());
        let snapshot = service.snapshot();
        assert_eq!(snapshot.current_playback, None);
        assert!(snapshot.skip.is_none());
        assert_eq!(snapshot.current_round, None);
        assert!(snapshot.audit.iter().any(|entry| matches!(
            &entry.event,
            AuditEvent::MotionExpired { playback: expired } if expired == &playback
        )));
    }

    #[test]
    fn kick_requires_approved_member() {
        let mut service = PartyService::new_with_policy("Kick Party", JoinPolicy::ApprovalRequired);
        let pending = service.request_join("Pending").expect("request");
        assert!(matches!(
            service.kick_participant(&pending.participant).unwrap_err(),
            ServiceError::NotApproved(participant) if participant == pending.participant
        ));
        let stranger = ParticipantId::new("stranger");
        assert!(matches!(
            service.kick_participant(&stranger).unwrap_err(),
            ServiceError::NotApproved(participant) if participant == stranger
        ));
        let snapshot = service.snapshot();
        assert_eq!(snapshot.pending_joins.len(), 1);
        assert!(!snapshot.audit.iter().any(|entry| matches!(
            &entry.event,
            AuditEvent::HostOverride {
                action: HostOverride::Kick { .. }
            }
        )));
    }

    #[test]
    fn kick_removes_pending_proposals_and_rotation() {
        let mut service = PartyService::new("Kick Party");
        let alice = service.request_join("Alice").expect("join").participant;
        let bob = service.request_join("Bob").expect("join").participant;
        let carol = service.request_join("Carol").expect("join").participant;
        service.submit_proposal(&alice, "A1").expect("proposal");
        service.submit_proposal(&alice, "A2").expect("proposal");
        service.submit_proposal(&bob, "B1").expect("proposal");
        service.submit_proposal(&carol, "C1").expect("proposal");

        service.kick_participant(&bob).expect("kick");
        let snapshot = service.snapshot();
        let member_ids: Vec<&ParticipantId> = snapshot
            .members
            .iter()
            .map(|member| &member.participant)
            .collect();
        assert_eq!(member_ids, vec![&alice, &carol]);
        let titles: Vec<&str> = snapshot
            .pending_proposals
            .iter()
            .map(|proposal| proposal.title.as_str())
            .collect();
        assert_eq!(titles, vec!["A1", "C1", "A2"]);
        assert!(snapshot.audit.iter().any(|entry| matches!(
            &entry.event,
            AuditEvent::HostOverride {
                action: HostOverride::Kick { participant }
            } if participant == &bob
        )));
        assert!(matches!(
            service.submit_proposal(&bob, "Late").unwrap_err(),
            ServiceError::NotApproved(participant) if participant == bob
        ));

        let first = service
            .auto_advance()
            .expect("advance")
            .expect("first turn");
        assert_eq!(first.participant, alice);
        assert_eq!(
            service
                .snapshot()
                .current_round
                .expect("live round")
                .eligible_order,
            vec![alice.clone(), carol.clone()]
        );
        let first_playback = service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;
        assert!(service.mark_playback_completed(&first_playback).unwrap());

        let mut turns = vec![(
            first.round,
            first.participant,
            first.proposal.track.source_id,
        )];
        while let Some(turn) = service.auto_advance().expect("advance") {
            let playback = service
                .snapshot()
                .current_playback
                .expect("playback")
                .playback_id;
            assert!(service.mark_playback_completed(&playback).unwrap());
            turns.push((turn.round, turn.participant, turn.proposal.track.source_id));
        }
        assert_eq!(
            turns,
            vec![
                (1, alice.clone(), "A1".to_owned()),
                (1, carol.clone(), "C1".to_owned()),
                (2, alice.clone(), "A2".to_owned()),
            ]
        );
        assert!(turns.iter().all(|(_, participant, _)| participant != &bob));

        // The kicked display name is freed.
        let rejoined = service.request_join("Bob").expect("name is free again");
        assert_eq!(rejoined.outcome, JoinOutcome::Admitted);
    }

    #[test]
    fn kick_current_owner_clears_playback_and_expires_skip() {
        let mut service = PartyService::new("Kick Current Party");
        let alice = service.request_join("Alice").expect("join").participant;
        let bob = service.request_join("Bob").expect("join").participant;
        service.submit_proposal(&alice, "A").expect("proposal");
        service.submit_proposal(&bob, "B").expect("proposal");

        let turn = service
            .auto_advance()
            .expect("advance")
            .expect("first turn");
        assert_eq!(turn.participant, alice);
        let first_round = turn.round;
        assert_eq!(first_round, 1);
        let playback = service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;
        service.open_skip_motion(60.0).expect("motion opens");

        service.kick_participant(&alice).expect("kick");
        let snapshot = service.snapshot();
        assert_eq!(snapshot.current_playback, None);
        assert!(snapshot.skip.is_none());
        assert_eq!(snapshot.members.len(), 1);
        assert_eq!(snapshot.members[0].participant, bob);
        assert!(snapshot.audit.iter().any(|entry| matches!(
            &entry.event,
            AuditEvent::HostOverride {
                action: HostOverride::Kick { participant }
            } if participant == &alice
        )));
        assert!(snapshot.audit.iter().any(|entry| matches!(
            &entry.event,
            AuditEvent::MotionExpired { playback: expired } if expired == &playback
        )));
        assert!(matches!(
            service.cast_vote(&alice, SkipVoteChoice::Yes).unwrap_err(),
            ServiceError::NotApproved(participant) if participant == alice
        ));

        // The remaining participant still gets the next turn in the sliding round.
        let next = service.auto_advance().expect("advance").expect("next turn");
        assert_eq!(next.round, first_round);
        assert_eq!(next.participant, bob);
        assert_eq!(next.proposal.track.source_id, "B");
    }

    #[test]
    fn kick_non_owner_preserves_playback_and_open_skip() {
        let mut service = PartyService::new("Kick Other Party");
        let alice = service.request_join("Alice").expect("join").participant;
        let bob = service.request_join("Bob").expect("join").participant;
        service.submit_proposal(&alice, "A").expect("proposal");
        service.submit_proposal(&bob, "B").expect("proposal");

        service
            .auto_advance()
            .expect("advance")
            .expect("first turn");
        let playback = service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;
        service.open_skip_motion(60.0).expect("motion opens");

        service.kick_participant(&bob).expect("kick");
        let snapshot = service.snapshot();
        assert_eq!(
            snapshot.current_playback.expect("playback").playback_id,
            playback
        );
        assert!(snapshot.skip.expect("skip view").open);
        assert!(
            snapshot
                .audit
                .iter()
                .all(|entry| !matches!(&entry.event, AuditEvent::MotionExpired { .. }))
        );
        assert!(matches!(
            service.cast_vote(&bob, SkipVoteChoice::Yes).unwrap_err(),
            ServiceError::NotApproved(participant) if participant == bob
        ));

        // Bob's pending proposal was removed, so the queue empties after the active round ends.
        assert!(service.auto_advance().expect("advance").is_none());
        assert_eq!(service.snapshot().current_playback, None);
    }

    #[test]
    fn host_member_is_idempotent_flagged_and_cannot_be_kicked() {
        let mut service = PartyService::new_with_policy("Host Party", JoinPolicy::Closed);
        assert_eq!(service.host_participant(), None);

        let host = service.ensure_host_member("  DJ Host  ").expect("host");
        assert_eq!(host, ParticipantId::new(HOST_PARTICIPANT_ID));
        assert_eq!(service.host_participant(), Some(&host));

        // Idempotent: a second call returns the same id and keeps the original display name.
        let again = service
            .ensure_host_member("Different Name")
            .expect("idempotent host");
        assert_eq!(again, host);

        let snapshot = service.snapshot();
        assert_eq!(snapshot.members.len(), 1);
        let member = &snapshot.members[0];
        assert_eq!(member.participant, host);
        assert_eq!(member.display_name, "DJ Host");
        assert!(member.is_host);
        assert_eq!(member.played_count, 0);
        assert_eq!(member.pending_count, 0);

        assert!(matches!(
            service.kick_participant(&host).unwrap_err(),
            ServiceError::NotApproved(participant) if participant == host
        ));
        assert_eq!(service.snapshot().members.len(), 1);
        assert!(service.submit_proposal(&host, "Host Track").is_ok());
        assert_eq!(service.snapshot().pending_proposals[0].played_count, 0);
        assert!(matches!(
            service.request_join("Guest").unwrap_err(),
            ServiceError::Lobby(LobbyError::LobbyClosed)
        ));

        // An empty display name defaults to "Host".
        let mut default_service = PartyService::new("Default Host Party");
        let default_host = default_service.ensure_host_member("   ").expect("host");
        assert_eq!(default_host, ParticipantId::new(HOST_PARTICIPANT_ID));
        assert_eq!(default_service.snapshot().members[0].display_name, "Host");
        assert!(default_service.snapshot().members[0].is_host);

        let mut long_service = PartyService::new("Long Host Name");
        let too_long = "x".repeat(MAX_DISPLAY_NAME_CHARS + 1);
        assert!(matches!(
            long_service.ensure_host_member(too_long).unwrap_err(),
            ServiceError::Lobby(LobbyError::DisplayNameTooLong { .. })
        ));
        assert_eq!(long_service.host_participant(), None);
    }

    #[test]
    fn host_name_collision_with_guest_is_rejected() {
        let mut service = PartyService::new("Collision Party");
        let _guest = service
            .request_join("Host")
            .expect("guest join")
            .participant;
        assert!(matches!(
            service.ensure_host_member(" host ").unwrap_err(),
            ServiceError::DisplayNameTaken(name) if name == "host"
        ));
        assert_eq!(service.host_participant(), None);
        assert!(
            service
                .snapshot()
                .members
                .iter()
                .all(|member| !member.is_host)
        );

        let host = service.ensure_host_member("Boss").expect("other host name");
        assert_eq!(service.host_participant(), Some(&host));
        assert_eq!(service.snapshot().members.len(), 2);
        assert!(matches!(
            service.request_join("boss").unwrap_err(),
            ServiceError::DisplayNameTaken(_)
        ));

        // Pending join requests also reserve their display name.
        let mut approval =
            PartyService::new_with_policy("Pending Collision", JoinPolicy::ApprovalRequired);
        approval.request_join("Desk").expect("pending join");
        assert!(matches!(
            approval.ensure_host_member("desk").unwrap_err(),
            ServiceError::DisplayNameTaken(_)
        ));
        assert_eq!(approval.host_participant(), None);
    }

    #[test]
    fn host_is_counted_fairly_and_can_propose() {
        let mut service = PartyService::new("Host Fair Party");
        let alice = service.request_join("Alice").expect("join").participant;
        service.submit_proposal(&alice, "A1").expect("proposal");
        service.submit_proposal(&alice, "A2").expect("proposal");

        let first = service
            .auto_advance()
            .expect("advance")
            .expect("first turn");
        assert_eq!(first.proposal.track.source_id, "A1");
        let first_playback = service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;
        assert!(service.mark_playback_completed(&first_playback).unwrap());

        // The host joins late with zero plays and immediately outranks one-play Alice.
        let host = service.ensure_host_member("Host").expect("host");
        service
            .submit_proposal(&host, "Host Track")
            .expect("host proposal");
        let snapshot = service.snapshot();
        let titles: Vec<&str> = snapshot
            .pending_proposals
            .iter()
            .map(|proposal| proposal.title.as_str())
            .collect();
        assert_eq!(titles, vec!["Host Track", "A2"]);
        assert_eq!(
            snapshot
                .pending_proposals
                .iter()
                .map(|proposal| (proposal.display_name.as_str(), proposal.played_count))
                .collect::<Vec<_>>(),
            vec![("Host", 0), ("Alice", 1)]
        );
        assert_eq!(
            snapshot.current_round.expect("live round").eligible_order,
            vec![alice.clone(), host.clone()]
        );
        let host_member = snapshot
            .members
            .iter()
            .find(|member| member.participant == host)
            .expect("host member");
        assert!(host_member.is_host);
        assert_eq!(host_member.played_count, 0);
        assert_eq!(host_member.pending_count, 1);
        let alice_member = snapshot
            .members
            .iter()
            .find(|member| member.participant == alice)
            .expect("alice member");
        assert!(!alice_member.is_host);
        assert_eq!(alice_member.played_count, 1);
        assert_eq!(alice_member.pending_count, 1);

        let host_turn = service.auto_advance().expect("advance").expect("host turn");
        assert_eq!(host_turn.participant, host);
        assert_eq!(host_turn.round, 1);
        assert_eq!(host_turn.proposal.track.source_id, "Host Track");
        let host_playback = service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;
        assert!(service.mark_playback_completed(&host_playback).unwrap());

        let snapshot = service.snapshot();
        let host_member = snapshot
            .members
            .iter()
            .find(|member| member.participant == host)
            .expect("host member");
        assert_eq!(host_member.played_count, 1);
        assert_eq!(host_member.pending_count, 0);
        // Host's completion does not allow kicking the host either.
        assert!(matches!(
            service.kick_participant(&host).unwrap_err(),
            ServiceError::NotApproved(participant) if participant == host
        ));

        let alice_turn = service
            .auto_advance()
            .expect("advance")
            .expect("alice turn");
        assert_eq!(alice_turn.participant, alice);
        assert_eq!(alice_turn.round, 2);
        assert_eq!(alice_turn.proposal.track.source_id, "A2");
    }

    #[test]
    fn mark_playback_completed_validates_current_playback_and_audits() {
        let mut service = PartyService::new("Completion Party");
        let alice = service.request_join("Alice").expect("join").participant;
        let bob = service.request_join("Bob").expect("join").participant;
        service.submit_proposal(&alice, "A").expect("proposal");
        service.submit_proposal(&bob, "B").expect("proposal");

        let missing = PlaybackId::new("missing");
        assert!(!service.mark_playback_completed(&missing).unwrap());
        assert!(
            !service
                .snapshot()
                .audit
                .iter()
                .any(|entry| matches!(entry.event, AuditEvent::TrackCompleted { .. }))
        );

        let first = service
            .auto_advance()
            .expect("advance")
            .expect("first turn");
        assert_eq!(first.proposal.track.source_id, "A");
        let first_playback = service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;

        let wrong = PlaybackId::new("other-playback");
        assert!(!service.mark_playback_completed(&wrong).unwrap());
        let snapshot = service.snapshot();
        assert_eq!(
            snapshot
                .members
                .iter()
                .find(|member| member.participant == alice)
                .expect("alice")
                .played_count,
            0
        );
        assert!(
            !snapshot
                .audit
                .iter()
                .any(|entry| matches!(entry.event, AuditEvent::TrackCompleted { .. }))
        );

        assert!(service.mark_playback_completed(&first_playback).unwrap());
        let snapshot = service.snapshot();
        // The current playback is intentionally kept after completion.
        let playback = snapshot.current_playback.expect("current playback kept");
        assert_eq!(playback.playback_id, first_playback);
        assert_eq!(playback.played_count, 1);
        assert_eq!(
            snapshot
                .members
                .iter()
                .find(|member| member.participant == alice)
                .expect("alice")
                .played_count,
            1
        );
        assert!(snapshot.audit.iter().any(|entry| matches!(
            &entry.event,
            AuditEvent::TrackCompleted { playback, participant }
                if playback == &first_playback && participant == &alice
        )));
        assert_eq!(
            snapshot
                .audit
                .iter()
                .filter(|entry| matches!(entry.event, AuditEvent::TrackCompleted { .. }))
                .count(),
            1
        );

        let second = service
            .auto_advance()
            .expect("advance")
            .expect("second turn");
        assert_eq!(second.participant, bob);
        let second_playback = service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;

        // A stale id from the previous playback no longer matches the current one.
        assert!(!service.mark_playback_completed(&first_playback).unwrap());
        let snapshot = service.snapshot();
        assert_eq!(
            snapshot
                .members
                .iter()
                .find(|member| member.participant == alice)
                .expect("alice")
                .played_count,
            1
        );
        assert_eq!(
            snapshot
                .audit
                .iter()
                .filter(|entry| matches!(entry.event, AuditEvent::TrackCompleted { .. }))
                .count(),
            1
        );

        assert!(service.mark_playback_completed(&second_playback).unwrap());
        assert!(service.auto_advance().expect("advance").is_none());
        assert!(!service.mark_playback_completed(&second_playback).unwrap());
        assert_eq!(
            service
                .snapshot()
                .members
                .iter()
                .find(|member| member.participant == bob)
                .expect("bob")
                .played_count,
            1
        );
    }

    #[test]
    fn skipped_and_failed_playbacks_do_not_increment_played_count() {
        let mut service = PartyService::new("Skip Count Party");
        let alice = service.request_join("Alice").expect("join").participant;
        let bob = service.request_join("Bob").expect("join").participant;
        service.submit_proposal(&alice, "A1").expect("proposal");
        service.submit_proposal(&alice, "A2").expect("proposal");
        service.submit_proposal(&bob, "B1").expect("proposal");

        let first = service
            .auto_advance()
            .expect("advance")
            .expect("first turn");
        assert_eq!(first.proposal.track.source_id, "A1");
        let first_playback = service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;
        service.open_skip_motion(60.0).expect("motion opens");
        service
            .cast_vote(&alice, SkipVoteChoice::Yes)
            .expect("alice vote");
        assert_eq!(
            service
                .cast_vote(&bob, SkipVoteChoice::Yes)
                .expect("bob vote"),
            VoteOutcome::Passed
        );
        service.consume_passed_skip().expect("consume passed skip");
        assert!(!service.mark_playback_completed(&first_playback).unwrap());

        let snapshot = service.snapshot();
        assert_eq!(snapshot.current_playback, None);
        // Skipping consumed Alice's round-1 slot, so Bob's round-1 title is next.
        assert_eq!(
            snapshot
                .pending_proposals
                .iter()
                .map(|proposal| proposal.title.as_str())
                .collect::<Vec<_>>(),
            vec!["B1", "A2"]
        );
        assert_eq!(
            snapshot
                .members
                .iter()
                .find(|member| member.participant == alice)
                .expect("alice")
                .played_count,
            0
        );
        assert!(
            !snapshot
                .audit
                .iter()
                .any(|entry| matches!(entry.event, AuditEvent::TrackCompleted { .. }))
        );

        // Host skip ends the current playback without counting it as played.
        let second = service
            .auto_advance()
            .expect("advance")
            .expect("second turn");
        assert_eq!(second.proposal.track.source_id, "B1");
        assert_eq!(second.participant, bob);
        service.host_skip_current().expect("host skip");
        assert_eq!(
            service
                .snapshot()
                .members
                .iter()
                .find(|member| member.participant == alice)
                .expect("alice")
                .played_count,
            0
        );

        // Advancing without a completion callback also leaves Alice's count untouched.
        let third = service
            .auto_advance()
            .expect("advance")
            .expect("third turn");
        assert_eq!(third.participant, alice);
        assert_eq!(third.proposal.track.source_id, "A2");
        assert!(service.auto_advance().expect("advance").is_none());
        let snapshot = service.snapshot();
        assert_eq!(snapshot.current_playback, None);
        assert_eq!(
            snapshot
                .members
                .iter()
                .map(|member| (member.display_name.as_str(), member.played_count))
                .collect::<Vec<_>>(),
            vec![("Alice", 0), ("Bob", 0)]
        );
        assert!(
            !snapshot
                .audit
                .iter()
                .any(|entry| matches!(entry.event, AuditEvent::TrackCompleted { .. }))
        );
    }

    #[test]
    fn snapshot_pending_order_and_live_round_match_dynamic_ranking() {
        let mut service = PartyService::new("Snapshot Party");
        let alice = service.request_join("Alice").expect("join").participant;
        let bob = service.request_join("Bob").expect("join").participant;
        let carol = service.request_join("Carol").expect("join").participant;
        service
            .submit_external_proposal(&alice, "A1", "youtube", "a1-src")
            .expect("proposal");
        service
            .submit_external_proposal(&alice, "A2", "youtube", "a2-src")
            .expect("proposal");
        service
            .submit_external_proposal(&bob, "B1", "soundcloud", "b-src")
            .expect("proposal");
        service.submit_proposal(&carol, "C1").expect("proposal");

        let snapshot = service.snapshot();
        assert_eq!(
            snapshot
                .pending_proposals
                .iter()
                .map(|proposal| proposal.title.as_str())
                .collect::<Vec<_>>(),
            vec!["A1", "B1", "C1", "A2"]
        );
        assert_eq!(
            snapshot
                .pending_proposals
                .iter()
                .map(|proposal| (
                    proposal.display_name.as_str(),
                    proposal.provider.as_str(),
                    proposal.source_id.as_str(),
                    proposal.played_count,
                ))
                .collect::<Vec<_>>(),
            vec![
                ("Alice", "youtube", "a1-src", 0),
                ("Bob", "soundcloud", "b-src", 0),
                ("Carol", "manual", "C1", 0),
                ("Alice", "youtube", "a2-src", 0),
            ]
        );
        let round = snapshot.current_round.expect("live round");
        assert_eq!(round.number, 1);
        assert_eq!(
            round.eligible_order,
            vec![alice.clone(), bob.clone(), carol.clone()]
        );
        assert_eq!(
            service.peek_next_turn().map(|proposal| proposal.id),
            Some(snapshot.pending_proposals[0].proposal_id.clone())
        );
        assert_eq!(
            service.next_pending_track(),
            Some(("youtube".to_owned(), "a1-src".to_owned()))
        );

        let first = service
            .auto_advance()
            .expect("advance")
            .expect("first turn");
        assert_eq!(first.proposal.track.source_id, "a1-src");
        let playback = service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;
        assert!(service.mark_playback_completed(&playback).unwrap());

        let snapshot = service.snapshot();
        assert_eq!(
            snapshot
                .pending_proposals
                .iter()
                .map(|proposal| (proposal.title.as_str(), proposal.played_count))
                .collect::<Vec<_>>(),
            vec![("B1", 0), ("C1", 0), ("A2", 1)]
        );
        let round = snapshot.current_round.expect("live round");
        assert_eq!(round.number, 1);
        assert_eq!(
            round.eligible_order,
            vec![alice.clone(), bob.clone(), carol.clone()]
        );
        assert_eq!(snapshot.current_playback.expect("playback").played_count, 1);

        let expected_turns = [
            (1u32, bob.clone(), "b-src"),
            (1, carol.clone(), "C1"),
            (2, alice.clone(), "a2-src"),
        ];
        for (round_number, participant, source) in expected_turns {
            let turn = service
                .auto_advance()
                .expect("advance")
                .expect("turn exists");
            assert_eq!(turn.round, round_number);
            assert_eq!(turn.participant, participant);
            assert_eq!(turn.proposal.track.source_id, source);
            let playback = service
                .snapshot()
                .current_playback
                .expect("playback")
                .playback_id;
            assert!(service.mark_playback_completed(&playback).unwrap());
        }
        assert!(service.auto_advance().expect("advance").is_none());
        let snapshot = service.snapshot();
        assert!(snapshot.pending_proposals.is_empty());
        assert_eq!(snapshot.current_round, None);
    }

    #[test]
    fn service_accepts_unlimited_additions_and_reranks_on_every_addition() {
        let mut service = PartyService::new("Unlimited Party");
        let alice = service.request_join("Alice").expect("join").participant;
        for index in 0..5 {
            service
                .submit_proposal(&alice, format!("Alice {index}"))
                .expect("unlimited pending proposals");
        }
        assert_eq!(service.snapshot().members[0].pending_count, 5);

        let first = service
            .auto_advance()
            .expect("advance")
            .expect("first turn");
        assert_eq!(first.proposal.track.source_id, "Alice 0");
        let playback_id = service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;
        assert!(
            service
                .mark_playback_completed(&playback_id)
                .expect("complete")
        );

        let bob = service.request_join("Bob").expect("join").participant;
        service
            .submit_external_proposal(&bob, "Bob 0", "youtube", "bob-0")
            .expect("bob add");
        let snapshot = service.snapshot();
        assert_eq!(snapshot.pending_proposals[0].title, "Bob 0");
        assert_eq!(
            snapshot.current_round.expect("live round").eligible_order,
            vec![alice.clone(), bob.clone()]
        );

        let before = snapshot.pending_proposals.len();
        service
            .submit_proposal(&alice, "Alice 5")
            .expect("sixth addition accepted");
        let after = service.snapshot();
        assert_eq!(after.pending_proposals.len(), before + 1);
        assert_eq!(after.pending_proposals[0].title, "Bob 0");
        assert_eq!(
            after
                .members
                .iter()
                .find(|member| member.participant == alice)
                .expect("alice member")
                .pending_count,
            5
        );
    }

    #[test]
    fn remove_pending_proposal_removes_track_audits_and_reranks() {
        let mut service = PartyService::new("Moderation Party");
        let alice = service.request_join("Alice").expect("join").participant;
        let bob = service.request_join("Bob").expect("join").participant;
        service
            .submit_external_proposal(&alice, "A1", "youtube", "a1")
            .expect("a1");
        service
            .submit_external_proposal(&alice, "A2", "youtube", "a2")
            .expect("a2");
        service
            .submit_external_proposal(&bob, "B1", "youtube", "b1")
            .expect("b1");
        let snapshot = service.snapshot();
        let target = snapshot
            .pending_proposals
            .iter()
            .find(|proposal| proposal.title == "A1")
            .expect("A1 queued")
            .proposal_id
            .clone();
        let removed = service
            .remove_pending_proposal(&target)
            .expect("host removes pending proposal");
        assert_eq!(removed.id, target);

        let after = service.snapshot();
        assert!(
            after
                .pending_proposals
                .iter()
                .all(|proposal| proposal.proposal_id != target)
        );
        assert_eq!(after.pending_proposals.len(), 2);
        assert!(after.audit.iter().any(|entry| matches!(
            &entry.event,
            AuditEvent::ProposalRemoved { proposal, participant }
                if proposal == &target && participant == &alice
        )));
        assert_eq!(
            after
                .members
                .iter()
                .find(|member| member.participant == alice)
                .expect("alice member")
                .pending_count,
            1
        );
        let err = service
            .remove_pending_proposal(&target)
            .expect_err("already removed");
        assert!(matches!(err, ServiceError::ProposalNotFound(id) if id == target));
    }

    #[test]
    fn playback_history_records_started_tracks_newest_first_and_caps_entries() {
        let mut service = PartyService::new("History Party");
        let alice = service.request_join("Alice").expect("join").participant;
        let bob = service.request_join("Bob").expect("join").participant;
        service
            .submit_external_proposal(&alice, "A1", "youtube", "a1")
            .expect("a1");
        service
            .submit_external_proposal(&bob, "B1", "soundcloud", "b1")
            .expect("b1");
        service.auto_advance().expect("advance").expect("A1");
        service.auto_advance().expect("advance").expect("B1");

        let snapshot = service.snapshot();
        assert_eq!(snapshot.history.len(), 2);
        assert_eq!(snapshot.history[0].title, "B1");
        assert_eq!(snapshot.history[0].provider, "soundcloud");
        assert_eq!(snapshot.history[0].source_id, "b1");
        assert_eq!(snapshot.history[0].participant, bob);
        assert_eq!(snapshot.history[0].display_name.as_deref(), Some("Bob"));
        assert_eq!(snapshot.history[1].title, "A1");
        assert_eq!(snapshot.history[1].participant, alice);

        service.host_skip_current().expect("host skip");
        assert_eq!(service.snapshot().history.len(), 2);

        let mut long_history = PartyService::new("History Cap Party");
        let carol = long_history
            .request_join("Carol")
            .expect("join")
            .participant;
        for index in 0..(MAX_PLAYBACK_HISTORY_ENTRIES + 5) {
            long_history
                .submit_proposal(&carol, format!("T{index}"))
                .expect("proposal accepted");
            long_history
                .auto_advance()
                .expect("advance")
                .expect("turn exists");
        }
        let capped = long_history.snapshot();
        assert_eq!(capped.history.len(), MAX_PLAYBACK_HISTORY_ENTRIES);
        assert_eq!(
            capped.history[0].title,
            format!("T{}", MAX_PLAYBACK_HISTORY_ENTRIES + 4)
        );
        assert_eq!(capped.history.last().expect("oldest retained").title, "T5");
    }

    #[test]
    fn identical_operations_produce_identical_snapshots() {
        fn run() -> PartyService {
            let mut service = PartyService::new("Deterministic Party");
            let host = service.ensure_host_member("Host").expect("host");
            let alice = service.request_join("Alice").expect("join").participant;
            let bob = service.request_join("Bob").expect("join").participant;
            service.submit_proposal(&alice, "A1").expect("proposal");
            service.submit_proposal(&alice, "A2").expect("proposal");
            service.submit_proposal(&bob, "B1").expect("proposal");
            service.submit_proposal(&host, "H1").expect("host proposal");

            for _ in 0..3 {
                if service.auto_advance().expect("advance").is_none() {
                    break;
                }
                let playback = service
                    .snapshot()
                    .current_playback
                    .expect("playback")
                    .playback_id;
                service
                    .mark_playback_completed(&playback)
                    .expect("mark completed");
            }
            service
        }

        let first = run();
        let second = run();
        assert_eq!(first.snapshot(), second.snapshot());
    }

    #[test]
    fn passed_skip_marks_history_skipped_by_vote_without_counting_played() {
        let mut service = approved_service(&["alice", "bob", "carol"]);
        let ids: Vec<ParticipantId> = service
            .snapshot()
            .members
            .iter()
            .map(|member| member.participant.clone())
            .collect();
        service
            .submit_proposal(&ids[0], "Track A")
            .expect("proposal");
        service.auto_advance().expect("advance").expect("turn");
        let playback_id = service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;

        service.open_skip_motion(0.0).expect("opens immediately");
        assert_eq!(
            service.cast_vote(&ids[0], SkipVoteChoice::No).unwrap(),
            VoteOutcome::Open
        );
        assert_eq!(
            service.cast_vote(&ids[1], SkipVoteChoice::Yes).unwrap(),
            VoteOutcome::Open
        );
        assert_eq!(
            service.cast_vote(&ids[2], SkipVoteChoice::Yes).unwrap(),
            VoteOutcome::Passed
        );
        service.consume_passed_skip().expect("consume passed skip");

        let snapshot = service.snapshot();
        let entry = snapshot
            .history
            .iter()
            .find(|entry| entry.playback_id == playback_id)
            .expect("history entry");
        assert_eq!(entry.outcome, PlaybackOutcome::SkippedByVote);
        assert_eq!(entry.skip_yes, Some(2));
        assert_eq!(entry.skip_no, Some(1));
        assert_eq!(entry.skip_eligible, Some(3));
        assert_eq!(
            snapshot
                .members
                .iter()
                .find(|member| member.participant == ids[0])
                .expect("alice")
                .played_count,
            0
        );
        assert_eq!(service.snapshot().history, snapshot.history);
        assert_eq!(
            serde_json::to_value(entry.outcome).expect("serialize outcome"),
            serde_json::json!("skipped_by_vote")
        );
    }

    #[test]
    fn completion_host_skip_and_failure_update_history_outcomes() {
        let mut service = approved_service(&["alice", "bob"]);
        let ids: Vec<ParticipantId> = service
            .snapshot()
            .members
            .iter()
            .map(|member| member.participant.clone())
            .collect();
        service.submit_proposal(&ids[0], "A1").expect("proposal");
        service.submit_proposal(&ids[0], "A2").expect("proposal");
        service.submit_proposal(&ids[1], "B1").expect("proposal");

        service.auto_advance().expect("advance").expect("turn");
        let completed_id = service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;
        assert!(service.mark_playback_completed(&completed_id).unwrap());

        service.auto_advance().expect("advance").expect("turn");
        let host_skipped_id = service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;
        service.host_skip_current().expect("host skip");

        service.auto_advance().expect("advance").expect("turn");
        let failed_id = service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;
        assert!(service.mark_playback_failed(&failed_id));
        assert!(!service.mark_playback_failed(&PlaybackId::new("missing")));

        let snapshot = service.snapshot();
        let outcome_of = |playback_id: &PlaybackId| {
            snapshot
                .history
                .iter()
                .find(|entry| &entry.playback_id == playback_id)
                .expect("history entry")
                .outcome
        };
        assert_eq!(outcome_of(&completed_id), PlaybackOutcome::Completed);
        assert_eq!(outcome_of(&host_skipped_id), PlaybackOutcome::SkippedByHost);
        assert_eq!(outcome_of(&failed_id), PlaybackOutcome::Failed);
        assert_eq!(
            snapshot
                .members
                .iter()
                .find(|member| member.participant == ids[0])
                .expect("alice")
                .played_count,
            1
        );
        assert_eq!(
            snapshot
                .members
                .iter()
                .find(|member| member.participant == ids[1])
                .expect("bob")
                .played_count,
            0
        );
        assert_eq!(service.snapshot().history, snapshot.history);
    }

    #[test]
    fn track_likes_toggle_validate_snapshot_and_survive_replay() {
        let mut service = PartyService::new_with_policy("Like Party", JoinPolicy::ApprovalRequired);
        let host = service.ensure_host_member("Host").expect("host");
        let alice_join = service.request_join("Alice").expect("request");
        service
            .approve_join(&alice_join.participant)
            .expect("approve");
        let alice = alice_join.participant;
        let pending_bob = service.request_join("Bob").expect("request").participant;
        let stranger = ParticipantId::new("stranger");

        service
            .submit_external_proposal(&alice, "Song", "youtube", "vid-1")
            .expect("proposal");
        service.auto_advance().expect("advance").expect("turn");

        let initial = service.snapshot().current_playback.expect("playback");
        assert_eq!(initial.like_count, 0);
        assert!(initial.liked_by.is_empty());

        assert!(
            service
                .toggle_track_like(&alice, " youtube ", " vid-1 ")
                .expect("alice likes")
        );
        assert!(
            service
                .toggle_track_like(&host, "youtube", "vid-1")
                .expect("host likes")
        );
        assert_eq!(service.like_count("youtube", "vid-1"), 2);
        assert_eq!(
            service.track_likers(" youtube ", " vid-1 "),
            vec![host.clone(), alice.clone()]
        );
        let snapshot = service.snapshot();
        let playback = snapshot.current_playback.expect("playback");
        let mut expected = vec![host.as_str().to_owned(), alice.as_str().to_owned()];
        expected.sort();
        assert_eq!(playback.like_count, 2);
        assert_eq!(playback.liked_by, expected);

        // Toggling again removes the like for that participant only.
        assert!(
            !service
                .toggle_track_like(&alice, "youtube", "vid-1")
                .expect("alice unlikes")
        );
        assert_eq!(service.like_count("youtube", "vid-1"), 1);
        assert_eq!(service.track_likers("youtube", "vid-1"), vec![host.clone()]);
        assert!(
            service
                .toggle_track_like(&alice, "youtube", "vid-1")
                .expect("alice relikes")
        );

        assert!(matches!(
            service
                .toggle_track_like(&pending_bob, "youtube", "vid-1")
                .unwrap_err(),
            ServiceError::NotApproved(participant) if participant == pending_bob
        ));
        assert!(matches!(
            service
                .toggle_track_like(&stranger, "youtube", "vid-1")
                .unwrap_err(),
            ServiceError::NotApproved(participant) if participant == stranger
        ));
        assert!(matches!(
            service
                .toggle_track_like(&alice, "   ", "vid-1")
                .unwrap_err(),
            ServiceError::InvalidSource(_)
        ));
        assert!(matches!(
            service
                .toggle_track_like(&alice, "youtube", "bad\nid")
                .unwrap_err(),
            ServiceError::InvalidSource(_)
        ));

        // Likes are keyed by provider/source, so replaying the same track keeps them.
        service.host_skip_current().expect("host skip");
        service
            .submit_external_proposal(&alice, "Song Again", "youtube", "vid-1")
            .expect("replay proposal");
        service.auto_advance().expect("advance").expect("turn");
        let replayed = service.snapshot().current_playback.expect("playback");
        assert_eq!(replayed.like_count, 2);
        assert_eq!(replayed.liked_by, expected);
    }

    #[test]
    fn seed_track_likes_replaces_and_roundtrips_deterministically() {
        let mut service = PartyService::new("Seed Party");
        let seeded = BTreeMap::from([
            (
                "youtube:vid-1".to_owned(),
                vec!["p-1".to_owned(), "host".to_owned(), "p-1".to_owned()],
            ),
            ("soundcloud:track:2".to_owned(), vec!["p-0".to_owned()]),
        ]);
        service.seed_track_likes(seeded.clone());
        assert_eq!(
            service.all_track_likes(),
            BTreeMap::from([
                ("soundcloud:track:2".to_owned(), vec!["p-0".to_owned()]),
                (
                    "youtube:vid-1".to_owned(),
                    vec!["host".to_owned(), "p-1".to_owned()]
                ),
            ])
        );
        assert_eq!(service.like_count("youtube", "vid-1"), 2);
        assert_eq!(service.like_count("soundcloud", "track:2"), 1);
        assert_eq!(
            service.track_likers("youtube", "vid-1"),
            vec![ParticipantId::new("host"), ParticipantId::new("p-1")]
        );

        service.seed_track_likes(vec![("youtube:video-b".to_owned(), vec!["p-2".to_owned()])]);
        assert_eq!(
            service.all_track_likes(),
            BTreeMap::from([("youtube:video-b".to_owned(), vec!["p-2".to_owned()])])
        );
        assert_eq!(service.like_count("youtube", "vid-1"), 0);
        assert!(service.track_likers("soundcloud", "track:2").is_empty());
    }
    #[test]
    fn tracks_artist_metadata_for_lyrics_and_history() {
        let mut service = PartyService::new("Artist Party");
        let host = service.ensure_host_member("Host").expect("host");
        let alice = service.request_join("Alice").expect("join").participant;
        service
            .submit_external_proposal_with_artist(
                &alice,
                "Mais qui est la belette",
                "youtube",
                "M1wM3jvOpKQ",
                Some("Manau - Topic"),
            )
            .expect("proposal");
        assert_eq!(
            service.track_artist("youtube", "M1wM3jvOpKQ"),
            Some("Manau - Topic")
        );
        assert_eq!(
            service.track_artist(" YouTube ", " M1wM3jvOpKQ "),
            Some("Manau - Topic")
        );
        service.set_track_artist("youtube", "bad", "bad\nartist");
        assert_eq!(service.track_artist("youtube", "bad"), None);
        assert_eq!(
            service
                .track_artists_snapshot()
                .get(&("youtube".to_owned(), "M1wM3jvOpKQ".to_owned()))
                .map(String::as_str),
            Some("Manau - Topic")
        );
        // Manual proposals can still be submitted without artist metadata.
        service
            .submit_proposal(&host, "Manual")
            .expect("manual proposal");
    }

    #[test]
    fn track_metadata_and_availability_propagate_to_snapshot_views() {
        let mut service = PartyService::new("Metadata Party");
        service.ensure_host_member("Host").expect("host");
        let alice = service.request_join("Alice").expect("join").participant;
        let provider = "youtube";
        let source_id = "meta-video";

        service.set_track_artist(provider, source_id, "Host Artist");
        // A guest fallback artist never overrides authoritative host metadata.
        service
            .submit_external_proposal_with_artist(
                &alice,
                "Metadata Song",
                provider,
                source_id,
                Some("Guest Artist"),
            )
            .expect("proposal");
        assert_eq!(
            service.track_artist(provider, source_id),
            Some("Host Artist")
        );

        service.set_track_availability(provider, source_id, true, Some("cache"));
        let metadata = service
            .track_metadata(provider, source_id)
            .cloned()
            .expect("metadata");
        assert_eq!(metadata.artist.as_deref(), Some("Host Artist"));
        assert!(metadata.cached);
        assert_eq!(metadata.origin.as_deref(), Some("cache"));

        let pending = service.snapshot();
        let proposal = pending
            .pending_proposals
            .iter()
            .find(|proposal| proposal.source_id == source_id)
            .expect("pending proposal");
        assert_eq!(proposal.artist.as_deref(), Some("Host Artist"));
        assert!(proposal.cached);
        assert_eq!(proposal.origin.as_deref(), Some("cache"));

        service.start_next_round().expect("round");
        service.next_turn().expect("turn").expect("turn exists");
        let playing = service.snapshot();
        let current = playing.current_playback.expect("current playback");
        assert_eq!(current.artist.as_deref(), Some("Host Artist"));
        assert!(current.cached);
        assert_eq!(current.origin.as_deref(), Some("cache"));
        let history = playing.history.first().expect("history entry");
        assert_eq!(history.artist.as_deref(), Some("Host Artist"));
        assert!(history.cached);
        assert_eq!(history.origin.as_deref(), Some("cache"));

        // Clearing availability updates both current playback and history while preserving artist.
        service.set_track_availability(provider, source_id, false, Some("not-an-origin"));
        let cleared = service.snapshot();
        let current = cleared.current_playback.expect("current playback");
        assert_eq!(current.artist.as_deref(), Some("Host Artist"));
        assert!(!current.cached);
        assert_eq!(current.origin, None);
        let history = cleared.history.first().expect("history entry");
        assert_eq!(history.artist.as_deref(), Some("Host Artist"));
        assert!(!history.cached);
        assert_eq!(history.origin, None);

        // Invalid artists/keys/origins are ignored or sanitized.
        service.set_track_artist(provider, source_id, "bad\nartist");
        assert_eq!(
            service.track_artist(provider, source_id),
            Some("Host Artist")
        );
        service.set_track_metadata(
            provider,
            "bad-origin",
            TrackMetadata {
                artist: Some("  ".to_owned()),
                cached: false,
                origin: Some("remote".to_owned()),
            },
        );
        assert_eq!(service.track_metadata(provider, "bad-origin"), None);
        service.set_track_metadata("", "id", TrackMetadata::default());
        assert_eq!(service.track_metadata("", "id"), None);
    }

    #[test]
    fn track_metadata_storage_is_bounded_and_old_snapshots_still_deserialize() {
        let mut service = PartyService::new("Bounded Metadata");
        for index in 0..(MAX_TRACK_METADATA_ENTRIES + 25) {
            service.set_track_artist("youtube", &format!("video-{index}"), "Artist");
        }
        assert_eq!(
            service.track_metadata_snapshot().len(),
            MAX_TRACK_METADATA_ENTRIES
        );
        assert!(service.track_metadata("youtube", "video-0").is_none());
        assert!(
            service
                .track_metadata(
                    "youtube",
                    &format!("video-{}", MAX_TRACK_METADATA_ENTRIES + 24)
                )
                .is_some()
        );

        let old_pending: PendingProposalView = serde_json::from_value(serde_json::json!({
            "participant": "p-1",
            "display_name": "Alice",
            "proposal_id": "proposal-0",
            "title": "Song",
            "submitted_seq": 1,
            "provider": "youtube",
            "source_id": "vid-1",
            "played_count": 0,
            "round": 1,
            "bpm": null,
            "style_tags": [],
            "analysis_confidence": 0.0
        }))
        .expect("old pending view");
        assert_eq!(old_pending.artist, None);
        assert!(!old_pending.cached);
        assert_eq!(old_pending.origin, None);

        let old_playback: PlaybackView = serde_json::from_value(serde_json::json!({
            "playback_id": "playback-1",
            "round": 1,
            "participant": "p-1",
            "display_name": "Alice",
            "title": "Song",
            "provider": "youtube",
            "source_id": "vid-1",
            "played_count": 0,
            "like_count": 0,
            "liked_by": []
        }))
        .expect("old playback view");
        assert_eq!(old_playback.artist, None);
        assert!(!old_playback.cached);
        assert_eq!(old_playback.origin, None);

        let old_history: PlaybackHistoryEntry = serde_json::from_value(serde_json::json!({
            "playback_id": "playback-1",
            "round": 1,
            "participant": "p-1",
            "display_name": "Alice",
            "title": "Song",
            "provider": "youtube",
            "source_id": "vid-1",
            "outcome": "playing",
            "skip_yes": null,
            "skip_no": null,
            "skip_eligible": null
        }))
        .expect("old history view");
        assert_eq!(old_history.artist, None);
        assert!(!old_history.cached);
        assert_eq!(old_history.origin, None);
    }

    #[test]
    fn join_request_and_approval_emit_exact_ordered_events() {
        let (mut service, bus, captured) =
            recording_service("Events Party", JoinPolicy::ApprovalRequired);
        assert!(Arc::ptr_eq(&service.event_bus(), &bus));

        let join = service.request_join("Alice").expect("request");
        assert_eq!(join.outcome, JoinOutcome::Pending);
        let events = take_events(&captured);
        assert_eq!(events.len(), 1);
        let requested = &events[0];
        assert_eq!(requested.id, 1);
        assert!(requested.timestamp_secs > 0);
        assert_eq!(requested.kind, DomainEventKind::GuestJoinRequested);
        assert_eq!(
            requested.actor,
            Some(EventActor {
                participant: join.participant.as_str().to_owned(),
                display_name: Some("Alice".to_owned()),
            })
        );
        assert_eq!(requested.track, None);

        assert!(matches!(
            service.request_join("alice").unwrap_err(),
            ServiceError::DisplayNameTaken(_)
        ));
        assert!(matches!(
            service
                .approve_join(&ParticipantId::new("ghost"))
                .unwrap_err(),
            ServiceError::Lobby(LobbyError::NotPending(_))
        ));
        assert!(matches!(
            service
                .reject_join(&ParticipantId::new("ghost"))
                .unwrap_err(),
            ServiceError::Lobby(LobbyError::NotPending(_))
        ));
        assert!(take_events(&captured).is_empty());

        service.approve_join(&join.participant).expect("approve");
        let events = take_events(&captured);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].id, 2);
        assert_eq!(events[0].kind, DomainEventKind::GuestJoinApproved);
        assert_eq!(events[0].actor, requested.actor);
        assert_eq!(events[0].track, None);

        // Rejected closed-lobby joins and host setup emit no events.
        let (mut closed_service, _, closed_events) =
            recording_service("Closed Party", JoinPolicy::Closed);
        assert!(closed_service.request_join("Bob").is_err());
        assert!(take_events(&closed_events).is_empty());

        let (mut host_service, _, host_events) = recording_service("Host Party", JoinPolicy::Open);
        host_service
            .ensure_host_member("Host")
            .expect("host member");
        assert!(take_events(&host_events).is_empty());
    }

    #[test]
    fn open_lobby_join_emits_requested_then_approved() {
        let (mut service, _bus, captured) = recording_service("Open Events", JoinPolicy::Open);
        let join = service.request_join("Bob").expect("join");
        assert_eq!(join.outcome, JoinOutcome::Admitted);

        let events = take_events(&captured);
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].id, 1);
        assert_eq!(events[0].kind, DomainEventKind::GuestJoinRequested);
        assert_eq!(events[1].id, 2);
        assert_eq!(events[1].kind, DomainEventKind::GuestJoinApproved);
        let expected_actor = Some(EventActor {
            participant: join.participant.as_str().to_owned(),
            display_name: Some("Bob".to_owned()),
        });
        assert_eq!(events[0].actor, expected_actor);
        assert_eq!(events[1].actor, expected_actor);
        assert!(events.iter().all(|event| event.track.is_none()));

        assert!(matches!(
            service.request_join("Bob").unwrap_err(),
            ServiceError::DisplayNameTaken(_)
        ));
        assert!(take_events(&captured).is_empty());
    }

    #[test]
    fn kick_emits_host_removed_with_actor_and_preserves_audit() {
        let (mut service, _bus, captured) = recording_service("Kick Events", JoinPolicy::Open);
        let host = service.ensure_host_member("Host").expect("host");
        let alice = service.request_join("Alice").expect("join").participant;
        let bob = service.request_join("Bob").expect("join").participant;
        service.set_join_policy(JoinPolicy::ApprovalRequired);
        let pending_request = service.request_join("Queued").expect("pending");
        assert_eq!(pending_request.outcome, JoinOutcome::Pending);
        let _ = take_events(&captured);

        service.kick_participant(&bob).expect("kick");
        let events = take_events(&captured);
        assert_eq!(events.len(), 1);
        let removed = &events[0];
        assert_eq!(
            removed.kind,
            DomainEventKind::GuestRemoved {
                reason: REMOVAL_REASON_HOST_REMOVED.to_owned(),
            }
        );
        assert_eq!(
            removed.actor,
            Some(EventActor {
                participant: bob.as_str().to_owned(),
                display_name: Some("Bob".to_owned()),
            })
        );
        assert_eq!(removed.track, None);
        assert!(removed.timestamp_secs > 0);

        let snapshot = service.snapshot();
        assert!(
            snapshot
                .members
                .iter()
                .all(|member| member.participant != bob)
        );
        assert!(
            snapshot
                .members
                .iter()
                .any(|member| member.participant == alice)
        );
        assert!(snapshot.audit.iter().any(|entry| matches!(
            &entry.event,
            AuditEvent::HostOverride {
                action: HostOverride::Kick { participant }
            } if participant == &bob
        )));

        // Rejected kicks (already removed, host, pending, stranger) emit nothing.
        assert!(service.kick_participant(&bob).is_err());
        assert!(service.kick_participant(&host).is_err());
        assert!(
            service
                .kick_participant(&pending_request.participant)
                .is_err()
        );
        assert!(
            service
                .kick_participant(&ParticipantId::new("stranger"))
                .is_err()
        );
        assert!(take_events(&captured).is_empty());

        // The removed display name is free again and a rejoin emits new join events.
        let rejoined = service.request_join("Bob").expect("rejoin");
        assert_eq!(rejoined.outcome, JoinOutcome::Pending);
        let rejoin_events = take_events(&captured);
        assert_eq!(rejoin_events.len(), 1);
        assert_eq!(rejoin_events[0].kind, DomainEventKind::GuestJoinRequested);
        let _ = host;
    }

    #[test]
    fn leave_participant_emits_quit_and_releases_turn_slot_without_host_audit() {
        let (mut service, _bus, captured) = recording_service("Leave Events", JoinPolicy::Open);
        let host = service.ensure_host_member("Host").expect("host");
        let alice = service.request_join("Alice").expect("join").participant;
        let bob = service.request_join("Bob").expect("join").participant;
        service.submit_proposal(&alice, "A1").expect("A1");
        service.submit_proposal(&alice, "A2").expect("A2");
        service.submit_proposal(&bob, "B1").expect("B1");

        let first = service
            .auto_advance()
            .expect("advance")
            .expect("first turn");
        assert_eq!(first.participant, alice);
        assert_eq!(first.proposal.track.source_id, "A1");
        let first_round = first.round;
        let first_playback = service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;
        let _ = take_events(&captured);

        service
            .leave_participant(&alice)
            .expect("guest leaves party");
        let events = take_events(&captured);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, DomainEventKind::GuestQuit);
        assert_eq!(
            events[0].actor,
            Some(EventActor {
                participant: alice.as_str().to_owned(),
                display_name: Some("Alice".to_owned()),
            })
        );
        assert_eq!(events[0].track, None);

        let snapshot = service.snapshot();
        let playback = snapshot
            .current_playback
            .as_ref()
            .expect("leaving must not stop the current playback");
        assert_eq!(playback.playback_id, first_playback);
        assert_eq!(playback.display_name.as_deref(), Some("Alice"));
        assert!(snapshot.skip.is_none());
        assert_eq!(
            snapshot
                .members
                .iter()
                .map(|member| member.participant.clone())
                .collect::<Vec<_>>(),
            vec![host.clone(), bob.clone()]
        );
        let pending_titles: Vec<&str> = snapshot
            .pending_proposals
            .iter()
            .map(|proposal| proposal.title.as_str())
            .collect();
        assert!(
            pending_titles.contains(&"A2") && pending_titles.contains(&"B1"),
            "leaving must preserve the guest's pending music in Up next: {pending_titles:?}"
        );
        assert_eq!(
            snapshot
                .pending_proposals
                .iter()
                .find(|proposal| proposal.title == "A2")
                .map(|proposal| proposal.display_name.as_str()),
            Some("Alice")
        );
        let history_entry = snapshot
            .history
            .iter()
            .find(|entry| entry.playback_id == first_playback)
            .expect("history entry");
        assert_eq!(history_entry.outcome, PlaybackOutcome::Playing);
        let audit_text = serde_json::to_string(&snapshot.audit).expect("audit json");
        assert!(!audit_text.contains("host_override"));

        // Returning with the same identity re-admits the guest without duplicating the
        // scheduler slot and keeps their pending queue entries intact.
        let rejoined = service
            .request_rejoin(alice.clone(), "Alice")
            .expect("rejoin preserved identity");
        assert_eq!(rejoined.participant, alice);
        assert_eq!(rejoined.outcome, JoinOutcome::Admitted);
        let snapshot = service.snapshot();
        assert!(
            snapshot
                .members
                .iter()
                .any(|member| member.participant == alice)
        );
        let pending_titles: Vec<&str> = snapshot
            .pending_proposals
            .iter()
            .map(|proposal| proposal.title.as_str())
            .collect();
        assert!(pending_titles.contains(&"A2") && pending_titles.contains(&"B1"));

        // The departed owner's track can still complete normally for history/audit coherence.
        assert!(
            service
                .mark_playback_completed(&first_playback)
                .expect("mark completed")
        );
        let snapshot = service.snapshot();
        let history_entry = snapshot
            .history
            .iter()
            .find(|entry| entry.playback_id == first_playback)
            .expect("history entry");
        assert_eq!(history_entry.outcome, PlaybackOutcome::Completed);

        // Preserved pending entries continue advancing in-round.
        let next = service.auto_advance().expect("advance").expect("next turn");
        assert_eq!(next.round, first_round);
        assert!(matches!(
            next.proposal.track.source_id.as_str(),
            "A2" | "B1"
        ));

        // Host, non-members, pending requests and unknown ids cannot leave.
        service.set_join_policy(JoinPolicy::ApprovalRequired);
        let pending = service.request_join("Pending").expect("pending join");
        assert_eq!(pending.outcome, JoinOutcome::Pending);
        let _ = take_events(&captured);
        assert!(service.leave_participant(&host).is_err());
        assert!(service.leave_participant(&pending.participant).is_err());
        assert!(
            service
                .leave_participant(&ParticipantId::new("stranger"))
                .is_err()
        );
        assert!(take_events(&captured).is_empty());
    }

    #[test]
    fn remove_offline_participant_emits_grace_reason_and_keeps_playback_and_skip() {
        let (mut service, _bus, captured) = recording_service("Offline Events", JoinPolicy::Open);
        let host = service.ensure_host_member("Host").expect("host");
        let alice = service.request_join("Alice").expect("join").participant;
        let bob = service.request_join("Bob").expect("join").participant;
        service.submit_proposal(&bob, "B1").expect("B1");
        service.submit_proposal(&alice, "A1").expect("A1");
        service.submit_proposal(&bob, "B2").expect("B2");

        let first = service
            .auto_advance()
            .expect("advance")
            .expect("first turn");
        assert_eq!(first.participant, bob);
        assert_eq!(first.proposal.track.source_id, "B1");
        let first_round = first.round;
        let playback_id = service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;
        service.open_skip_motion(0.0).expect("skip opens");
        let _ = take_events(&captured);

        service
            .remove_offline_participant(&bob)
            .expect("offline removal");
        let events = take_events(&captured);
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].kind,
            DomainEventKind::GuestRemoved {
                reason: REMOVAL_REASON_OFFLINE_GRACE_EXPIRED.to_owned(),
            }
        );
        assert_eq!(
            events[0].actor,
            Some(EventActor {
                participant: bob.as_str().to_owned(),
                display_name: Some("Bob".to_owned()),
            })
        );
        assert_eq!(events[0].track, None);

        let snapshot = service.snapshot();
        let playback = snapshot
            .current_playback
            .as_ref()
            .expect("offline removal must not stop the current playback");
        assert_eq!(playback.playback_id, playback_id);
        assert_eq!(playback.display_name.as_deref(), Some("Bob"));
        let skip = snapshot.skip.as_ref().expect("open skip stays open");
        assert!(skip.open);
        assert_eq!(skip.yes_votes, 0);
        // Bob was unvoted when removed, so he is dropped from the eligible denominator.
        assert_eq!(skip.eligible_voters, 2);
        assert_eq!(
            skip.eligible_participants,
            vec![host.as_str().to_owned(), alice.as_str().to_owned()]
        );
        assert_eq!(skip.requested_by, None);
        assert_eq!(skip.requested_by_name, None);
        assert_eq!(
            snapshot
                .members
                .iter()
                .map(|member| member.participant.clone())
                .collect::<Vec<_>>(),
            vec![host.clone(), alice.clone()]
        );
        assert_eq!(
            snapshot
                .pending_proposals
                .iter()
                .map(|proposal| proposal.title.as_str())
                .collect::<Vec<_>>(),
            vec!["A1"]
        );
        let history_entry = snapshot
            .history
            .iter()
            .find(|entry| entry.playback_id == playback_id)
            .expect("history entry");
        assert_eq!(history_entry.outcome, PlaybackOutcome::Playing);
        assert!(
            snapshot
                .audit
                .iter()
                .all(|entry| !matches!(&entry.event, AuditEvent::MotionExpired { .. }))
        );
        let audit_text = serde_json::to_string(&snapshot.audit).expect("audit json");
        assert!(!audit_text.contains("host_override"));

        // The removed participant can no longer vote; with two eligible voters left, a single
        // No ballot from the host makes a strict majority impossible and rejects immediately.
        assert!(matches!(
            service.cast_vote(&bob, SkipVoteChoice::Yes).unwrap_err(),
            ServiceError::NotApproved(participant) if participant == bob
        ));
        assert_eq!(
            service
                .cast_vote(&host, SkipVoteChoice::No)
                .expect("host vote"),
            VoteOutcome::Rejected
        );
        let events = take_events(&captured);
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].kind,
            DomainEventKind::SkipVoteRejected {
                playback_id: playback_id.to_string(),
                reason: SKIP_REJECTION_REASON_REJECTED.to_owned(),
            }
        );
        assert!(matches!(
            service.cast_vote(&alice, SkipVoteChoice::Yes).unwrap_err(),
            ServiceError::Vote(VoteError::MotionClosed(VoteOutcome::Rejected))
        ));
        assert!(take_events(&captured).is_empty());

        // The removed participant's active turn slot is released.
        let next = service.auto_advance().expect("advance").expect("next turn");
        assert_eq!(next.participant, alice);
        assert_eq!(next.round, first_round);
        assert_eq!(next.proposal.track.source_id, "A1");

        let _ = take_events(&captured);
        assert!(service.remove_offline_participant(&host).is_err());
        assert!(service.remove_offline_participant(&bob).is_err());
        assert!(
            service
                .remove_offline_participant(&ParticipantId::new("stranger"))
                .is_err()
        );
        assert!(take_events(&captured).is_empty());
    }

    #[test]
    fn skip_vote_events_emit_opened_passed_rejected_and_never_duplicate() {
        let (mut service, _bus, captured) = recording_service("Skip Events", JoinPolicy::Open);
        let alice = service.request_join("Alice").expect("join").participant;
        let bob = service.request_join("Bob").expect("join").participant;
        let carol = service.request_join("Carol").expect("join").participant;
        service
            .submit_proposal(&alice, "Track A")
            .expect("proposal");
        service.auto_advance().expect("advance").expect("turn");
        let first_playback = service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;
        let _ = take_events(&captured);

        service.open_skip_motion(0.0).expect("open");
        assert!(matches!(
            service.open_skip_motion(0.0).unwrap_err(),
            ServiceError::MotionAlreadyOpen
        ));
        let events = take_events(&captured);
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].kind,
            DomainEventKind::SkipVoteOpened {
                playback_id: first_playback.to_string(),
                eligible_voters: 3,
            }
        );
        assert_eq!(events[0].actor, None);
        assert_eq!(
            events[0].track,
            Some(EventTrack {
                provider: "manual".to_owned(),
                source_id: "Track A".to_owned(),
                title: Some("Track A".to_owned()),
            })
        );

        assert_eq!(
            service.cast_vote(&alice, SkipVoteChoice::No).unwrap(),
            VoteOutcome::Open
        );
        assert!(take_events(&captured).is_empty());

        assert_eq!(
            service.cast_vote(&bob, SkipVoteChoice::No).unwrap(),
            VoteOutcome::Rejected
        );
        let events = take_events(&captured);
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].kind,
            DomainEventKind::SkipVoteRejected {
                playback_id: first_playback.to_string(),
                reason: SKIP_REJECTION_REASON_REJECTED.to_owned(),
            }
        );
        assert_eq!(
            events[0].actor,
            Some(EventActor {
                participant: bob.as_str().to_owned(),
                display_name: Some("Bob".to_owned()),
            })
        );
        assert_eq!(
            events[0]
                .track
                .as_ref()
                .and_then(|track| track.title.as_deref()),
            Some("Track A")
        );

        // Further votes after resolution fail and emit nothing.
        assert!(service.cast_vote(&carol, SkipVoteChoice::Yes).is_err());
        assert!(take_events(&captured).is_empty());

        // A passing motion emits exactly one passed event and consuming it is silent.
        service.set_join_policy(JoinPolicy::ApprovalRequired);
        let (mut pass_service, _pass_bus, pass_captured) =
            recording_service("Pass Events", JoinPolicy::Open);
        let dave = pass_service.request_join("Dave").expect("join").participant;
        let erin = pass_service.request_join("Erin").expect("join").participant;
        pass_service
            .submit_proposal(&dave, "Track B")
            .expect("proposal");
        pass_service.auto_advance().expect("advance").expect("turn");
        let pass_playback = pass_service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;
        let _ = take_events(&pass_captured);
        pass_service.open_skip_motion(0.0).expect("open");
        let opened = take_events(&pass_captured);
        assert_eq!(opened.len(), 1);
        assert!(matches!(
            opened[0].kind,
            DomainEventKind::SkipVoteOpened { .. }
        ));

        assert_eq!(
            pass_service
                .cast_vote(&dave, SkipVoteChoice::Yes)
                .expect("dave vote"),
            VoteOutcome::Open
        );
        assert!(take_events(&pass_captured).is_empty());
        assert_eq!(
            pass_service
                .cast_vote(&erin, SkipVoteChoice::Yes)
                .expect("erin vote"),
            VoteOutcome::Passed
        );
        let passed = take_events(&pass_captured);
        assert_eq!(passed.len(), 1);
        assert_eq!(
            passed[0].kind,
            DomainEventKind::SkipVotePassed {
                playback_id: pass_playback.to_string(),
                yes_votes: 2,
                no_votes: 0,
                eligible_voters: 2,
            }
        );
        assert_eq!(
            passed[0].actor,
            Some(EventActor {
                participant: erin.as_str().to_owned(),
                display_name: Some("Erin".to_owned()),
            })
        );
        assert_eq!(
            passed[0]
                .track
                .as_ref()
                .and_then(|track| track.title.as_deref()),
            Some("Track B")
        );
        pass_service
            .consume_passed_skip()
            .expect("consume passed skip");
        assert!(take_events(&pass_captured).is_empty());
    }

    #[test]
    fn request_skip_vote_emits_opened_once_and_resolves() {
        let (mut service, _bus, captured) = recording_service("Solo Skip", JoinPolicy::Open);
        let host = service.ensure_host_member("Host").expect("host");
        service
            .submit_proposal(&host, "Solo Track")
            .expect("proposal");
        service.auto_advance().expect("advance").expect("turn");
        let playback_id = service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;
        let _ = take_events(&captured);

        assert_eq!(
            service.request_skip_vote(&host, 0.0).expect("skip vote"),
            VoteOutcome::Passed
        );
        let events = take_events(&captured);
        assert_eq!(events.len(), 2);
        assert_eq!(
            events[0].kind,
            DomainEventKind::SkipVoteOpened {
                playback_id: playback_id.to_string(),
                eligible_voters: 1,
            }
        );
        assert_eq!(
            events[0].actor,
            Some(EventActor {
                participant: host.as_str().to_owned(),
                display_name: Some("Host".to_owned()),
            })
        );
        assert_eq!(
            events[1].kind,
            DomainEventKind::SkipVotePassed {
                playback_id: playback_id.to_string(),
                yes_votes: 1,
                no_votes: 0,
                eligible_voters: 1,
            }
        );
        assert_eq!(
            events[1].actor,
            Some(EventActor {
                participant: host.as_str().to_owned(),
                display_name: Some("Host".to_owned()),
            })
        );
        assert_eq!(
            events[1]
                .track
                .as_ref()
                .and_then(|track| track.title.as_deref()),
            Some("Solo Track")
        );

        // Duplicate and already-closed requests emit no new events.
        assert!(service.request_skip_vote(&host, 0.0).is_err());
        assert!(take_events(&captured).is_empty());
    }

    #[test]
    fn open_skip_motion_expiry_emits_rejected_expired_once() {
        let (mut service, _bus, captured) = recording_service("Expiry Events", JoinPolicy::Open);
        let alice = service.request_join("Alice").expect("join").participant;
        let bob = service.request_join("Bob").expect("join").participant;
        service.submit_proposal(&alice, "A").expect("A");
        service.submit_proposal(&bob, "B").expect("B");
        service
            .auto_advance()
            .expect("advance")
            .expect("first turn");
        let first_playback = service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;
        service.open_skip_motion(0.0).expect("open");
        let _ = take_events(&captured);

        let next = service
            .auto_advance()
            .expect("advance")
            .expect("second turn");
        assert_eq!(next.participant, bob);
        let events = take_events(&captured);
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].kind,
            DomainEventKind::SkipVoteRejected {
                playback_id: first_playback.to_string(),
                reason: SKIP_REJECTION_REASON_EXPIRED.to_owned(),
            }
        );
        assert_eq!(events[0].actor, None);
        assert_eq!(
            events[0]
                .track
                .as_ref()
                .and_then(|track| track.title.as_deref()),
            Some("A")
        );

        service.auto_advance().expect("advance idle");
        assert!(take_events(&captured).is_empty());
    }

    #[test]
    fn track_like_toggle_emits_liked_and_unliked_with_titles() {
        let (mut service, _bus, captured) = recording_service("Like Events", JoinPolicy::Open);
        let alice = service.request_join("Alice").expect("join").participant;
        let bob = service.request_join("Bob").expect("join").participant;
        service
            .submit_external_proposal(&alice, "Current Song", "youtube", "vid-1")
            .expect("proposal");
        service.auto_advance().expect("advance").expect("turn");
        service
            .submit_external_proposal(&bob, "Pending Song", "soundcloud", "sc-1")
            .expect("pending proposal");
        let _ = take_events(&captured);

        assert!(
            service
                .toggle_track_like(&alice, " youtube ", " vid-1 ")
                .expect("like")
        );
        let events = take_events(&captured);
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].kind,
            DomainEventKind::TrackLiked {
                provider: "youtube".to_owned(),
                source_id: "vid-1".to_owned(),
                like_count: 1,
            }
        );
        assert_eq!(
            events[0].actor,
            Some(EventActor {
                participant: alice.as_str().to_owned(),
                display_name: Some("Alice".to_owned()),
            })
        );
        assert_eq!(
            events[0].track,
            Some(EventTrack {
                provider: "youtube".to_owned(),
                source_id: "vid-1".to_owned(),
                title: Some("Current Song".to_owned()),
            })
        );

        assert!(
            !service
                .toggle_track_like(&alice, "youtube", "vid-1")
                .expect("unlike")
        );
        let events = take_events(&captured);
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].kind,
            DomainEventKind::TrackUnliked {
                provider: "youtube".to_owned(),
                source_id: "vid-1".to_owned(),
                like_count: 0,
            }
        );
        assert_eq!(
            events[0]
                .track
                .as_ref()
                .and_then(|track| track.title.as_deref()),
            Some("Current Song")
        );

        assert!(
            service
                .toggle_track_like(&bob, "soundcloud", "sc-1")
                .expect("pending track like")
        );
        let events = take_events(&captured);
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].kind,
            DomainEventKind::TrackLiked {
                provider: "soundcloud".to_owned(),
                source_id: "sc-1".to_owned(),
                like_count: 1,
            }
        );
        assert_eq!(
            events[0]
                .track
                .as_ref()
                .and_then(|track| track.title.as_deref()),
            Some("Pending Song")
        );

        // Rejected likes emit nothing.
        let stranger = ParticipantId::new("stranger");
        assert!(matches!(
            service
                .toggle_track_like(&stranger, "youtube", "vid-1")
                .unwrap_err(),
            ServiceError::NotApproved(participant) if participant == stranger
        ));
        assert!(matches!(
            service
                .toggle_track_like(&alice, "   ", "vid-1")
                .unwrap_err(),
            ServiceError::InvalidSource(_)
        ));
        assert!(matches!(
            service
                .toggle_track_like(&alice, "youtube", "bad\nid")
                .unwrap_err(),
            ServiceError::InvalidSource(_)
        ));
        assert!(take_events(&captured).is_empty());
    }

    #[test]
    fn shared_bus_subscriber_can_publish_reentrantly_during_service_transition() {
        let bus = Arc::new(EventBus::new());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let counter = Arc::new(Mutex::new(0usize));
        let nested_done = Arc::new(AtomicBool::new(false));

        let publish_bus = Arc::clone(&bus);
        let seen_sink = Arc::clone(&seen);
        let counter_sink = Arc::clone(&counter);
        let nested_flag = Arc::clone(&nested_done);
        bus.subscribe(move |event| {
            seen_sink.lock().expect("seen lock").push(event.id);
            *counter_sink.lock().expect("counter lock") += 1;
            if event.kind == DomainEventKind::GuestJoinRequested
                && !nested_flag.swap(true, Ordering::SeqCst)
            {
                let nested =
                    publish_bus.publish(DomainEvent::new(0, DomainEventKind::GuestOffline));
                assert_eq!(nested.id, 2);
            }
        });

        let mut service = PartyService::new_with_policy_and_events(
            "Reentrant Party",
            JoinPolicy::ApprovalRequired,
            Arc::clone(&bus),
        );
        assert!(Arc::ptr_eq(&service.event_bus(), &bus));

        let first = service.request_join("Alice").expect("join");
        assert_eq!(first.outcome, JoinOutcome::Pending);
        assert_eq!(*seen.lock().expect("seen lock"), vec![1, 2]);
        assert_eq!(*counter.lock().expect("counter lock"), 2);

        let second = service.request_join("Bob").expect("second join");
        assert_eq!(second.outcome, JoinOutcome::Pending);
        assert_eq!(*seen.lock().expect("seen lock"), vec![1, 2, 3]);
        assert_eq!(*counter.lock().expect("counter lock"), 3);
    }

    #[test]
    fn skip_vote_eligible_voters_exclude_offline_guests_and_keep_host_reachable() {
        let (mut service, _bus, captured) = recording_service("Reachability", JoinPolicy::Open);
        let host = service.ensure_host_member("Host").expect("host");
        let alice = service.request_join("Alice").expect("join").participant;
        let bob = service.request_join("Bob").expect("join").participant;
        service
            .submit_proposal(&host, "Reachability Track")
            .expect("proposal");
        service.auto_advance().expect("advance").expect("turn");
        let _ = take_events(&captured);

        // Only Alice and the host are reachable; Bob is offline and excluded at open.
        assert!(!service.set_reachable_participants([host.clone(), alice.clone()]));
        assert_eq!(
            service.request_skip_vote(&alice, 0.0).expect("alice vote"),
            VoteOutcome::Open
        );
        let skip = service.snapshot().skip.expect("skip view");
        assert_eq!(skip.eligible_voters, 2);
        assert!(
            skip.eligible_participants
                .contains(&host.as_str().to_owned())
        );
        assert!(
            skip.eligible_participants
                .contains(&alice.as_str().to_owned())
        );
        assert!(
            !skip
                .eligible_participants
                .contains(&bob.as_str().to_owned())
        );

        // Bob is offline at open, so he cannot vote even after becoming reachable again.
        assert!(!service.set_reachable_participants([host.clone(), alice.clone(), bob.clone()]));
        assert!(matches!(
            service.cast_vote(&bob, SkipVoteChoice::No).unwrap_err(),
            ServiceError::Vote(VoteError::IneligibleVoter(participant)) if participant == bob
        ));

        // Host-only motion auto-passes its own Yes ballot.
        let mut host_only = PartyService::new("Host Only");
        let solo_host = host_only.ensure_host_member("Host").expect("host");
        let offline = host_only.request_join("Offline").expect("join").participant;
        host_only
            .submit_proposal(&solo_host, "Solo Track")
            .expect("proposal");
        host_only.auto_advance().expect("advance").expect("turn");
        // Host stays reachable locally even when omitted from the transport reachability set.
        host_only.set_reachable_participants(Vec::<ParticipantId>::new());
        assert_eq!(
            host_only
                .request_skip_vote(&solo_host, 0.0)
                .expect("host vote"),
            VoteOutcome::Passed
        );
        let skip = host_only.snapshot().skip.expect("host-only skip");
        assert_eq!(skip.eligible_voters, 1);
        assert_eq!(
            skip.eligible_participants,
            vec![solo_host.as_str().to_owned()]
        );
        assert!(matches!(
            host_only.request_skip_vote(&offline, 0.0).unwrap_err(),
            ServiceError::SkipVoteClosed(VoteOutcome::Passed)
                | ServiceError::Vote(VoteError::IneligibleVoter(_))
        ));

        // Offline requester cannot open a motion.
        let mut offline_req = PartyService::new("Offline Requester");
        let host2 = offline_req.ensure_host_member("Host").expect("host");
        let guest = offline_req.request_join("Guest").expect("join").participant;
        offline_req
            .submit_proposal(&host2, "Track")
            .expect("proposal");
        offline_req.auto_advance().expect("advance").expect("turn");
        offline_req.set_reachable_participants([host2.clone()]);
        assert!(matches!(
            offline_req.request_skip_vote(&guest, 0.0).unwrap_err(),
            ServiceError::Vote(VoteError::IneligibleVoter(participant)) if participant == guest
        ));
        assert!(offline_req.snapshot().skip.is_none());
    }

    #[test]
    fn disconnect_during_open_skip_drops_unvoted_voter_and_resolves_once() {
        let (mut service, _bus, captured) = recording_service("Disconnect Skip", JoinPolicy::Open);
        let alice = service.request_join("Alice").expect("join").participant;
        let bob = service.request_join("Bob").expect("join").participant;
        let carol = service.request_join("Carol").expect("join").participant;
        service
            .submit_proposal(&alice, "Track Disconnect")
            .expect("proposal");
        service.auto_advance().expect("advance").expect("turn");
        let playback_id = service
            .snapshot()
            .current_playback
            .expect("playback")
            .playback_id;
        service.set_reachable_participants([alice.clone(), bob.clone(), carol.clone()]);
        let _ = take_events(&captured);

        assert_eq!(
            service.request_skip_vote(&alice, 0.0).expect("alice"),
            VoteOutcome::Open
        );
        let opened = take_events(&captured);
        assert_eq!(opened.len(), 1);
        assert!(matches!(
            opened[0].kind,
            DomainEventKind::SkipVoteOpened { .. }
        ));

        // Bob disconnects without voting: removed from denominator immediately.
        assert!(service.set_reachable_participants([alice.clone(), carol.clone()]));
        let skip = service.snapshot().skip.expect("skip view");
        assert!(skip.open);
        assert_eq!(skip.eligible_voters, 2);
        assert_eq!(skip.yes_votes, 1);
        assert!(take_events(&captured).is_empty());

        // Carol disconnects too: only Alice's yes ballot remains, so the motion passes once.
        assert!(service.set_reachable_participants([alice.clone()]));
        let skip = service.snapshot().skip.expect("skip view");
        assert_eq!(skip.outcome, VoteOutcome::Passed);
        assert_eq!(skip.eligible_voters, 1);
        assert_eq!(skip.yes_votes, 1);
        let events = take_events(&captured);
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].kind,
            DomainEventKind::SkipVotePassed {
                playback_id: playback_id.to_string(),
                yes_votes: 1,
                no_votes: 0,
                eligible_voters: 1,
            }
        );
        assert!(take_events(&captured).is_empty());

        // Repeated reachability churn and votes after resolution never re-emit events.
        assert!(!service.set_reachable_participants([alice.clone(), bob.clone(), carol.clone()]));
        assert!(matches!(
            service.cast_vote(&bob, SkipVoteChoice::No).unwrap_err(),
            ServiceError::Vote(VoteError::MotionClosed(VoteOutcome::Passed))
        ));
        assert!(take_events(&captured).is_empty());
    }

    #[test]
    fn voted_guest_disconnect_keeps_ballot_counted_in_denominator() {
        let (mut service, _bus, captured) = recording_service("Voted Disconnect", JoinPolicy::Open);
        let alice = service.request_join("Alice").expect("join").participant;
        let bob = service.request_join("Bob").expect("join").participant;
        service
            .submit_proposal(&alice, "Voted Track")
            .expect("proposal");
        service.auto_advance().expect("advance").expect("turn");
        service.set_reachable_participants([alice.clone(), bob.clone()]);
        let _ = take_events(&captured);

        service.open_skip_motion(0.0).expect("open");
        let _ = take_events(&captured);
        assert_eq!(
            service
                .cast_vote(&alice, SkipVoteChoice::Yes)
                .expect("alice"),
            VoteOutcome::Open
        );
        // Alice already voted; her disconnect keeps the ballot and denominator unchanged.
        assert!(!service.set_reachable_participants([bob.clone()]));
        let skip = service.snapshot().skip.expect("skip view");
        assert_eq!(skip.outcome, VoteOutcome::Open);
        assert_eq!(skip.eligible_voters, 2);
        assert_eq!(skip.votes_cast, 1);
        assert!(
            skip.eligible_participants
                .contains(&alice.as_str().to_owned())
        );

        // Bob's later vote resolves exactly once.
        assert_eq!(
            service.cast_vote(&bob, SkipVoteChoice::Yes).expect("bob"),
            VoteOutcome::Passed
        );
        let events = take_events(&captured);
        assert_eq!(events.len(), 1);
        assert!(matches!(
            events[0].kind,
            DomainEventKind::SkipVotePassed {
                yes_votes: 2,
                eligible_voters: 2,
                ..
            }
        ));
    }

    #[test]
    fn request_rejoin_reuses_existing_participant_identity_and_checks_other_names() {
        let mut service = PartyService::new_with_policy("Rejoin", JoinPolicy::Open);
        let host = service.ensure_host_member("Host").expect("host");
        let first = service.request_join("Alice").expect("join").participant;
        service.set_join_policy(JoinPolicy::ApprovalRequired);
        service.leave_participant(&first).expect("leave");

        // The same session identity re-enters under the current policy without a new id.
        let rejoined = service
            .request_rejoin(first.clone(), "Alice")
            .expect("rejoin");
        assert_eq!(rejoined.participant, first);
        assert_eq!(rejoined.outcome, JoinOutcome::Pending);
        assert_eq!(rejoined.display_name, "Alice");

        // Another identity cannot steal the display name.
        let other = ParticipantId::new("p-99");
        assert!(matches!(
            service.request_rejoin(other.clone(), "Alice").unwrap_err(),
            ServiceError::DisplayNameTaken(name) if name == "Alice"
        ));

        // Rejoining with a fresh id after a reused numeric id never collides.
        service.set_join_policy(JoinPolicy::Open);
        let next = service.request_join("Bob").expect("next join");
        assert_ne!(next.participant, first);
        assert_ne!(next.participant, host);
    }

    #[test]
    fn host_identity_rename_label_collision_and_snapshot_propagation() {
        let mut service = PartyService::new_with_policy("Host Identity", JoinPolicy::Open);
        let host = service.ensure_host_member("Host").expect("host");
        let _alice = service.request_join("Alice").expect("join").participant;

        service.set_host_display_name("DJ Alex").expect("rename");
        // Legacy/custom badge labels are ignored: the label is permanently "Host".
        service.set_host_label("Master").expect("label ignored");
        let snapshot = service.snapshot();
        assert_eq!(snapshot.host_label, "Host");
        assert_eq!(service.host_label(), "Host");
        let host_member = snapshot
            .members
            .iter()
            .find(|member| member.participant == host)
            .expect("host member");
        assert_eq!(host_member.display_name, "DJ Alex");

        // Case-insensitive collision with guest names is rejected; renaming to own name is ok.
        assert!(matches!(
            service.set_host_display_name("alice").unwrap_err(),
            ServiceError::DisplayNameTaken(_)
        ));
        assert!(service.set_host_display_name("  DJ Alex  ").is_ok());
        assert!(matches!(
            service.request_join("dj alex").unwrap_err(),
            ServiceError::DisplayNameTaken(_)
        ));

        service.set_host_label("   ").expect("empty label ignored");
        assert_eq!(service.snapshot().host_label, "Host");
        assert!(
            service
                .set_host_label("x".repeat(MAX_HOST_LABEL_CHARS + 1))
                .is_ok()
        );
        assert_eq!(service.snapshot().host_label, "Host");
        assert!(service.set_host_label("bad\nlabel").is_ok());
        assert_eq!(service.snapshot().host_label, "Host");

        // Legacy serialized snapshots carrying a customized label normalize back to "Host".
        let mut legacy_json = serde_json::to_value(service.snapshot()).expect("snapshot json");
        legacy_json["host_label"] = serde_json::Value::String("Custom Label".to_owned());
        let legacy_snapshot: PartySnapshot =
            serde_json::from_value(legacy_json).expect("legacy snapshot");
        assert_eq!(legacy_snapshot.host_label, "Host");
        let serialized = serde_json::to_value(service.snapshot()).expect("snapshot json");
        assert_eq!(serialized["host_label"], "Host");

        // Playback attribution uses the customized host display name.
        let turn = {
            service
                .submit_external_proposal(&host, "Host Song", "local", "host-track")
                .expect("proposal");
            service.auto_advance().expect("advance").expect("turn")
        };
        assert_eq!(turn.participant, host);
        assert_eq!(
            service
                .snapshot()
                .current_playback
                .expect("current")
                .display_name
                .as_deref(),
            Some("DJ Alex")
        );
    }

    #[test]
    fn auto_fill_lifecycle_is_exactly_one_and_preserves_host_fairness() {
        let mut service = PartyService::new_with_policy("Auto Fill", JoinPolicy::Open);
        let host = service.ensure_host_member("Host").expect("host");

        let first = service
            .set_auto_fill("Auto Track", "local", "auto-1", Some("Artist"))
            .expect("auto fill");
        let snapshot = service.snapshot();
        assert_eq!(snapshot.pending_proposals.len(), 1);
        assert!(snapshot.pending_proposals[0].auto_filled);
        assert_eq!(snapshot.pending_proposals[0].proposal_id, first.proposal_id);
        // Replacing keeps exactly one pending auto-fill.
        let second = service
            .set_auto_fill("Replacement", "local", "auto-2", None)
            .expect("replace");
        assert_eq!(service.snapshot().pending_proposals.len(), 1);
        assert_eq!(
            service
                .auto_fill_pending()
                .map(|auto| auto.proposal_id.clone()),
            Some(second.proposal_id.clone())
        );

        let played_before = service
            .snapshot()
            .members
            .iter()
            .find(|member| member.participant == host)
            .expect("host")
            .played_count;
        let turn = service.auto_advance().expect("advance").expect("turn");
        assert_eq!(turn.participant, host);
        let current = service.snapshot().current_playback.expect("current");
        assert!(current.auto_filled);
        assert_eq!(current.title, "Replacement");
        let playback_id = current.playback_id.clone();
        assert!(
            service
                .mark_playback_completed(&playback_id)
                .expect("complete")
        );
        let played_after = service
            .snapshot()
            .members
            .iter()
            .find(|member| member.participant == host)
            .expect("host")
            .played_count;
        assert_eq!(played_before, played_after);
        assert!(service.auto_fill_pending().is_none());
        assert!(service.auto_advance().expect("idle").is_none());
        assert!(service.snapshot().current_playback.is_none());

        // User submission removes pending auto-fill and suppresses immediate re-add.
        let pending = service
            .set_auto_fill("Pending Auto", "local", "auto-3", None)
            .expect("pending auto");
        service
            .submit_external_proposal(&host, "User Pick", "youtube", "vid")
            .expect("user proposal");
        assert!(service.auto_fill_pending().is_none());
        assert!(service.auto_fill_suppressed());
        assert!(
            service
                .snapshot()
                .pending_proposals
                .iter()
                .all(|p| !p.auto_filled)
        );
        assert!(matches!(
            service
                .set_auto_fill("Blocked", "local", "auto-4", None)
                .unwrap_err(),
            ServiceError::AutoFillNotAllowed(_)
        ));
        let audit = service.snapshot().audit;
        assert!(audit.iter().any(|entry| matches!(
            &entry.event,
            AuditEvent::ProposalRemoved { proposal, .. } if proposal == &pending.proposal_id
        )));

        // Host removal of a pending auto-fill leaves the queue empty and records audit.
        let mut other = PartyService::new_with_policy("Removal", JoinPolicy::Open);
        let other_host = other.ensure_host_member("Host").expect("host");
        let auto = other
            .set_auto_fill("Remove Me", "local", "auto-r", None)
            .expect("auto");
        other
            .remove_pending_proposal(&auto.proposal_id)
            .expect("remove auto");
        assert!(other.auto_fill_pending().is_none());
        assert!(other.auto_fill_suppressed());
        assert!(other.snapshot().pending_proposals.is_empty());
        assert!(other.snapshot().audit.iter().any(|entry| matches!(
            &entry.event,
            AuditEvent::ProposalRemoved { participant, proposal }
                if participant == &other_host && proposal == &auto.proposal_id
        )));
    }

    #[test]
    fn persisted_session_round_trips_room_queue_playback_and_features() {
        let mut service =
            PartyService::new_with_policy("Resume Party", JoinPolicy::ApprovalRequired);
        let host = service.ensure_host_member("DJ Host").expect("host");
        let alice = service.request_join("Alice").expect("alice");
        service.approve_join(&alice.participant).expect("approve");
        let bob = service.request_join("Bob").expect("bob");
        service.approve_join(&bob.participant).expect("approve");
        let waiting = service.request_join("Waiting").expect("pending");
        assert_eq!(waiting.outcome, JoinOutcome::Pending);

        service.set_track_artist("youtube", "vid1", "Artist One");
        service.set_track_availability("youtube", "vid1", true, Some("cache"));
        service
            .submit_external_proposal(&host, "Host One", "youtube", "vid1")
            .expect("host proposal");
        service
            .submit_external_proposal(&alice.participant, "Alice One", "youtube", "vid2")
            .expect("alice one");
        service
            .submit_external_proposal(&alice.participant, "Alice Two", "youtube", "vid3")
            .expect("alice two");
        service
            .submit_external_proposal(&bob.participant, "Bob One", "youtube", "vid4")
            .expect("bob one");
        service.set_track_features(
            "youtube",
            "vid1",
            TrackFeatures {
                bpm: Some(124.0),
                bpm_confidence: 0.8,
                confidence: 0.8,
                ..TrackFeatures::default()
            },
        );
        service.start_next_round().expect("round");
        let current = service.next_turn().expect("turn").expect("current turn");
        assert_eq!(current.proposal.track.source_id, "vid1");
        service.open_skip_motion(0.0).expect("skip motion");
        service
            .toggle_track_like(&alice.participant, "youtube", "vid1")
            .expect("like");

        let before = service.snapshot();
        let likes_before = service.all_track_likes();
        let session = service.persisted_session();
        let json = serde_json::to_string(&session).expect("serialize session");
        let decoded: PersistedPartySession = serde_json::from_str(&json).expect("decode session");
        let mut restored = PartyService::new_with_policy("Different", JoinPolicy::Open);
        restored
            .restore_persisted_session(decoded)
            .expect("restore session");
        // Likes are seeded from their own store after restore, like the Master does.
        restored.seed_track_likes(likes_before.clone());
        let after = restored.snapshot();

        assert_eq!(after.party_name, "Resume Party");
        assert_eq!(after.join_policy, JoinPolicy::ApprovalRequired);
        assert_eq!(after.members, before.members);
        assert_eq!(after.pending_joins, before.pending_joins);
        assert_eq!(after.pending_proposals, before.pending_proposals);
        assert_eq!(after.current_round, before.current_round);
        assert_eq!(after.current_playback, before.current_playback);
        assert_eq!(after.skip, before.skip);
        assert_eq!(after.audit, before.audit);
        assert!(after.history.is_empty());
        assert_eq!(restored.host_display_name().as_deref(), Some("DJ Host"));
        assert_eq!(restored.track_artist("youtube", "vid1"), Some("Artist One"));
        assert_eq!(restored.all_track_likes(), likes_before);
        assert_eq!(
            after.pending_proposals[0].bpm,
            before.pending_proposals[0].bpm
        );
        let pending_order_before: Vec<_> = before
            .pending_proposals
            .iter()
            .map(|proposal| {
                (
                    proposal.round,
                    proposal.proposal_id.clone(),
                    proposal.participant.clone(),
                    proposal.source_id.clone(),
                )
            })
            .collect();
        let pending_order_after: Vec<_> = after
            .pending_proposals
            .iter()
            .map(|proposal| {
                (
                    proposal.round,
                    proposal.proposal_id.clone(),
                    proposal.participant.clone(),
                    proposal.source_id.clone(),
                )
            })
            .collect();
        assert_eq!(pending_order_after, pending_order_before);

        // Two restores from equivalent payloads remain deterministic and preserve new ids.
        let mut second = PartyService::new("Second");
        second
            .restore_persisted_session(
                serde_json::from_str(&serde_json::to_string(&session).expect("json"))
                    .expect("decode"),
            )
            .expect("restore second");
        let new_join = second
            .request_join("New Guest")
            .expect("join after restore");
        assert_ne!(new_join.participant.as_str(), "p-0");
        let new_proposal = second
            .submit_external_proposal(&host, "Fresh", "youtube", "vid9")
            .expect("proposal after restore");
        assert!(
            before
                .pending_proposals
                .iter()
                .all(|proposal| proposal.proposal_id != new_proposal.id)
        );

        // Direct check for an existing host name conflict is not relevant here; invalid
        // versions and missing host members must leave the target service untouched.
        let mut bad_version = service.persisted_session();
        bad_version.version = PARTY_SESSION_VERSION + 1;
        let mut target = PartyService::new("Target");
        target.ensure_host_member("Host").expect("target host");
        let target_before = target.snapshot();
        assert!(matches!(
            target.restore_persisted_session(bad_version),
            Err(ServiceError::InvalidSession(_))
        ));
        assert_eq!(target.snapshot(), target_before);
        let mut missing_host = service.persisted_session();
        missing_host.host_participant = None;
        assert!(matches!(
            target.restore_persisted_session(missing_host),
            Err(ServiceError::InvalidSession(_))
        ));
        assert_eq!(target.snapshot(), target_before);
    }

    #[test]
    fn persisted_session_round_trips_pending_auto_fill() {
        let mut service = PartyService::new("Auto Party");
        service.ensure_host_member("Host").expect("host");
        let auto = service
            .set_auto_fill("Auto Track", "local", "auto-1", Some("Artist"))
            .expect("auto fill");
        let mut restored = PartyService::new("Other");
        restored
            .restore_persisted_session(
                serde_json::from_str(
                    &serde_json::to_string(&service.persisted_session()).expect("json"),
                )
                .expect("decode"),
            )
            .expect("restore");
        let snapshot = restored.snapshot();
        assert_eq!(snapshot.pending_proposals.len(), 1);
        assert!(snapshot.pending_proposals[0].auto_filled);
        assert_eq!(snapshot.pending_proposals[0].proposal_id, auto.proposal_id);
        assert_eq!(snapshot.pending_proposals[0].title, "Auto Track");
        assert_eq!(
            restored
                .auto_fill_pending()
                .map(|pending| pending.proposal_id.as_str()),
            Some(auto.proposal_id.as_str())
        );
    }

    #[test]
    fn start_new_room_clears_guests_queue_and_playback_but_keeps_host_library_state() {
        let mut service = PartyService::new_with_policy("Room", JoinPolicy::ApprovalRequired);
        let host = service.ensure_host_member("Host Name").expect("host");
        let alice = service.request_join("Alice").expect("alice");
        service.approve_join(&alice.participant).expect("approve");
        let _waiting = service.request_join("Waiting").expect("pending");
        service
            .submit_external_proposal(&alice.participant, "Alice Song", "youtube", "vid1")
            .expect("proposal");
        service.set_track_artist("youtube", "vid1", "Artist");
        service.set_track_availability("youtube", "vid1", true, Some("cache"));
        service.set_track_features(
            "youtube",
            "vid1",
            TrackFeatures {
                bpm: Some(128.0),
                ..TrackFeatures::default()
            },
        );
        service
            .toggle_track_like(&alice.participant, "youtube", "vid1")
            .expect("like");
        service.start_next_round().expect("round");
        service.next_turn().expect("turn").expect("playing");
        let old_new_guest_id = service
            .request_join("Later Guest")
            .expect("join")
            .participant;
        let likes_before = service.all_track_likes();

        let new_host = service.start_new_room().expect("new room");
        assert_eq!(new_host, host);
        let snapshot = service.snapshot();
        assert_eq!(snapshot.party_name, "Room");
        assert_eq!(snapshot.join_policy, JoinPolicy::ApprovalRequired);
        assert_eq!(snapshot.members.len(), 1);
        assert_eq!(snapshot.members[0].participant, host);
        assert_eq!(snapshot.members[0].display_name, "Host Name");
        assert!(snapshot.members[0].is_host);
        assert!(snapshot.pending_joins.is_empty());
        assert!(snapshot.pending_proposals.is_empty());
        assert!(snapshot.current_round.is_none());
        assert!(snapshot.current_playback.is_none());
        assert!(snapshot.skip.is_none());
        assert!(snapshot.history.is_empty());
        assert!(service.auto_fill_pending().is_none());
        assert_eq!(service.all_track_likes(), likes_before);
        assert_eq!(service.track_artist("youtube", "vid1"), Some("Artist"));
        let next_guest = service.request_join("Fresh Guest").expect("fresh join");
        assert_ne!(next_guest.participant, old_new_guest_id);
        assert_ne!(next_guest.participant.as_str(), "p-0");
    }
}
