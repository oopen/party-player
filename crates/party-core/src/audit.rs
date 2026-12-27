//! Append-only, deterministic audit trail for moderation and queue decisions.

use serde::{Deserialize, Serialize};

use crate::ids::{ParticipantId, PlaybackId, ProposalId};
use crate::vote::{SkipVoteChoice, VoteOutcome};

/// Host moderation actions that must always remain attributable.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HostOverride {
    /// Host ended the current playback early.
    SkipCurrent,
    /// Host paused playback.
    Pause,
    /// Host resumed playback.
    Resume,
    /// Host removed a participant from the party.
    Kick {
        /// Removed participant.
        participant: ParticipantId,
    },
    /// Host locked the queue (no new proposals accepted).
    LockQueue,
    /// Host unlocked the queue.
    UnlockQueue,
    /// Host selected an Auto-DJ profile (e.g. `smart`, `smooth`, `off`).
    SetAutoDjProfile {
        /// Profile key selected by the host.
        profile: String,
    },
    /// Host rotated or paused the invite.
    RotateInvite,
}

/// Events recorded in the audit trail.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AuditEvent {
    /// The host performed an override action.
    HostOverride {
        /// Action performed.
        action: HostOverride,
    },
    /// A guest requested to join the party.
    JoinRequested {
        /// Requesting participant.
        participant: ParticipantId,
    },
    /// A join request was admitted (immediately under an open lobby or by host approval).
    JoinAdmitted {
        /// Admitted participant.
        participant: ParticipantId,
    },
    /// A pending join request was rejected by the host.
    JoinRejected {
        /// Rejected participant.
        participant: ParticipantId,
    },
    /// A proposal entered a participant's pending queue.
    ProposalSubmitted {
        /// Participant who proposed.
        participant: ParticipantId,
        /// Proposal identifier.
        proposal: ProposalId,
    },
    /// Host moderation removed a pending proposal from the queue.
    ProposalRemoved {
        /// Participant who had proposed the track.
        participant: ParticipantId,
        /// Proposal identifier.
        proposal: ProposalId,
    },
    /// A skip motion was opened for a playback.
    VoteOpened {
        /// Playback the motion is scoped to.
        playback: PlaybackId,
        /// Number of active participants eligible to vote.
        eligible_voters: usize,
    },
    /// A participant cast a final ballot.
    VoteCast {
        /// Playback the motion is scoped to.
        playback: PlaybackId,
        /// Voter.
        voter: ParticipantId,
        /// Ballot choice.
        choice: SkipVoteChoice,
    },
    /// A skip motion reached a final outcome (passed or rejected).
    VoteResolved {
        /// Playback the motion is scoped to.
        playback: PlaybackId,
        /// Final outcome.
        outcome: VoteOutcome,
    },
    /// An open skip motion expired on track change or transition start.
    MotionExpired {
        /// Playback the motion was scoped to.
        playback: PlaybackId,
    },
    /// A playback reached its natural end and counted as played for its proposer.
    TrackCompleted {
        /// Playback that completed normally.
        playback: PlaybackId,
        /// Participant whose proposal was playing.
        participant: ParticipantId,
    },
}

/// One numbered audit record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditEntry {
    /// Monotonic sequence starting at zero.
    pub sequence: u64,
    /// Recorded event.
    pub event: AuditEvent,
}

/// Append-only audit log. Sequence numbers are assigned by the log.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditLog {
    next_sequence: u64,
    entries: Vec<AuditEntry>,
}

impl AuditLog {
    /// Creates an empty audit log.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends an event and returns the stored record.
    pub fn record(&mut self, event: AuditEvent) -> AuditEntry {
        let entry = AuditEntry {
            sequence: self.next_sequence,
            event,
        };
        self.next_sequence += 1;
        self.entries.push(entry.clone());
        entry
    }

    /// Returns all entries in append order.
    #[must_use]
    pub fn entries(&self) -> &[AuditEntry] {
        &self.entries
    }

    /// Returns the number of recorded entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns whether the log is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_sequence_is_monotonic_and_stable() {
        let mut log = AuditLog::new();
        assert!(log.is_empty());

        let first = log.record(AuditEvent::HostOverride {
            action: HostOverride::SkipCurrent,
        });
        let second = log.record(AuditEvent::VoteCast {
            playback: PlaybackId::new("pb-1"),
            voter: ParticipantId::new("alice"),
            choice: SkipVoteChoice::Yes,
        });
        let third = log.record(AuditEvent::VoteResolved {
            playback: PlaybackId::new("pb-1"),
            outcome: VoteOutcome::Passed,
        });

        assert_eq!(first.sequence, 0);
        assert_eq!(second.sequence, 1);
        assert_eq!(third.sequence, 2);
        assert_eq!(log.len(), 3);
        assert_eq!(log.entries()[0], first);
        assert_eq!(log.entries()[2], third);
    }

    #[test]
    fn lobby_and_track_events_are_recorded_and_serializable() {
        let mut log = AuditLog::new();
        let events = [
            AuditEvent::JoinRequested {
                participant: ParticipantId::new("alice"),
            },
            AuditEvent::JoinAdmitted {
                participant: ParticipantId::new("alice"),
            },
            AuditEvent::JoinRejected {
                participant: ParticipantId::new("bob"),
            },
            AuditEvent::TrackCompleted {
                playback: PlaybackId::new("playback-1"),
                participant: ParticipantId::new("alice"),
            },
        ];
        for event in events {
            let json = serde_json::to_string(&event).expect("serialize");
            let back: AuditEvent = serde_json::from_str(&json).expect("deserialize");
            assert_eq!(back, event);
            log.record(event);
        }
        assert_eq!(log.len(), 4);
        assert!(
            log.entries()
                .iter()
                .enumerate()
                .all(|(index, entry)| { entry.sequence == index as u64 })
        );
    }

    #[test]
    fn track_completed_uses_snake_case_tag_and_fields() {
        let event = AuditEvent::TrackCompleted {
            playback: PlaybackId::new("playback-7"),
            participant: ParticipantId::new("host"),
        };
        let value = serde_json::to_value(&event).expect("serialize");
        assert_eq!(
            value,
            serde_json::json!({
                "type": "track_completed",
                "playback": "playback-7",
                "participant": "host",
            })
        );
    }
}
