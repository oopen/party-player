//! Core party entities shared by scheduling, voting and audit layers.

use serde::{Deserialize, Serialize};

use crate::ids::{ParticipantId, ProposalId};

/// A provider-scoped reference to a track. The core never resolves media.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TrackRef {
    /// Media provider key, e.g. `youtube`, `soundcloud`, `local` or `invidious`.
    pub provider: String,
    /// Identifier inside the provider (video id, local file hash, ...).
    pub source_id: String,
}

impl TrackRef {
    /// Creates a track reference.
    #[must_use]
    pub fn new(provider: impl Into<String>, source_id: impl Into<String>) -> Self {
        Self {
            provider: provider.into(),
            source_id: source_id.into(),
        }
    }
}

/// A proposal submitted by a participant and still waiting to be played.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proposal {
    /// Unique proposal identifier.
    pub id: ProposalId,
    /// Participant who submitted the proposal.
    pub participant: ParticipantId,
    /// Track referenced by the proposal.
    pub track: TrackRef,
    /// Monotonic submission sequence, used for deterministic ordering.
    pub submitted_seq: u64,
}

/// A participant registered in the party.
///
/// Presence (`active`) is maintained by the application layer and supplied explicitly to
/// the skip-vote logic; the scheduler only cares about pending proposals.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Participant {
    /// Party-scoped participant identity.
    pub id: ParticipantId,
    /// Display name shown in the UI.
    pub display_name: String,
    /// Whether the participant counts as active for voting.
    pub active: bool,
}

impl Participant {
    /// Creates a participant.
    #[must_use]
    pub fn new(id: ParticipantId, display_name: impl Into<String>, active: bool) -> Self {
        Self {
            id,
            display_name: display_name.into(),
            active,
        }
    }
}
