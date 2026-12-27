//! Deterministic admission lobby.
//!
//! The lobby is a pure state machine: it decides whether a join request is admitted
//! immediately, queued for host approval, or refused. Pending requests keep their arrival
//! order and are only visible to the host layer.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ids::ParticipantId;

/// Maximum accepted display-name length, in Unicode scalar values, after trimming.
pub const MAX_DISPLAY_NAME_CHARS: usize = 32;

/// Admission policy selected by the host.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JoinPolicy {
    /// Guests are admitted immediately.
    Open,
    /// Guests wait in the lobby until the host approves or rejects them.
    #[default]
    ApprovalRequired,
    /// No new guest is admitted.
    Closed,
}

/// A validated join request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinRequest {
    /// Party-scoped participant identity.
    pub participant: ParticipantId,
    /// Trimmed display name (1..=32 characters).
    pub display_name: String,
    /// Monotonic arrival sequence assigned by the lobby.
    pub sequence: u64,
}

/// Result of a join request when it is accepted by the current policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JoinOutcome {
    /// The participant is immediately a member.
    Admitted,
    /// The request is queued and awaits a host decision.
    Pending,
}

/// Errors returned by lobby operations.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum LobbyError {
    /// The display name was empty after trimming.
    #[error("display name must not be empty")]
    EmptyDisplayName,

    /// The display name exceeds [`MAX_DISPLAY_NAME_CHARS`].
    #[error("display name is too long (max {max} characters)")]
    DisplayNameTooLong {
        /// Maximum accepted character count.
        max: usize,
    },

    /// The lobby is closed to new requests.
    #[error("the lobby is closed")]
    LobbyClosed,

    /// The participant is already an approved member.
    #[error("participant is already a member: {0}")]
    AlreadyMember(ParticipantId),

    /// The participant already has a pending request.
    #[error("participant already has a pending request: {0}")]
    AlreadyPending(ParticipantId),

    /// No pending request exists for the participant.
    #[error("no pending request for participant: {0}")]
    NotPending(ParticipantId),

    /// The participant is not an approved member.
    #[error("participant is not an approved member: {0}")]
    NotMember(ParticipantId),
}

/// Admission lobby state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lobby {
    policy: JoinPolicy,
    next_sequence: u64,
    pending: Vec<JoinRequest>,
    approved: BTreeMap<ParticipantId, JoinRequest>,
}

impl Default for Lobby {
    fn default() -> Self {
        Self::new(JoinPolicy::default())
    }
}

impl Lobby {
    /// Creates an empty lobby with the given admission policy.
    #[must_use]
    pub fn new(policy: JoinPolicy) -> Self {
        Self {
            policy,
            next_sequence: 0,
            pending: Vec::new(),
            approved: BTreeMap::new(),
        }
    }

    /// Returns the current admission policy.
    #[must_use]
    pub fn policy(&self) -> JoinPolicy {
        self.policy
    }

    /// Changes the admission policy. Existing pending requests are preserved.
    pub fn set_policy(&mut self, policy: JoinPolicy) {
        self.policy = policy;
    }

    /// Submits a join request.
    ///
    /// The display name is trimmed and validated. Depending on the policy the participant is
    /// admitted immediately (`Open`), queued in arrival order (`ApprovalRequired`), or refused
    /// (`Closed`).
    pub fn request_join(
        &mut self,
        participant: ParticipantId,
        display_name: impl AsRef<str>,
    ) -> Result<JoinOutcome, LobbyError> {
        let trimmed = display_name.as_ref().trim();
        if trimmed.is_empty() {
            return Err(LobbyError::EmptyDisplayName);
        }
        if trimmed.chars().count() > MAX_DISPLAY_NAME_CHARS {
            return Err(LobbyError::DisplayNameTooLong {
                max: MAX_DISPLAY_NAME_CHARS,
            });
        }
        if self.approved.contains_key(&participant) {
            return Err(LobbyError::AlreadyMember(participant));
        }
        if self
            .pending
            .iter()
            .any(|request| request.participant == participant)
        {
            return Err(LobbyError::AlreadyPending(participant));
        }
        if self.policy == JoinPolicy::Closed {
            return Err(LobbyError::LobbyClosed);
        }

        let request = JoinRequest {
            participant: participant.clone(),
            display_name: trimmed.to_owned(),
            sequence: self.next_sequence,
        };
        self.next_sequence += 1;

        if self.policy == JoinPolicy::Open {
            self.approved.insert(participant, request);
            Ok(JoinOutcome::Admitted)
        } else {
            // Closed was rejected above, so this is ApprovalRequired.
            self.pending.push(request);
            Ok(JoinOutcome::Pending)
        }
    }

    /// Adds a pre-approved member directly, bypassing the admission policy.
    ///
    /// This is reserved for trusted party roles such as the host, so it works even when the
    /// lobby is `ApprovalRequired` or `Closed`. The display name is trimmed and validated like
    /// a regular join request; duplicate participant identities are rejected.
    pub fn add_approved(
        &mut self,
        participant: ParticipantId,
        display_name: impl AsRef<str>,
    ) -> Result<JoinRequest, LobbyError> {
        let trimmed = display_name.as_ref().trim();
        if trimmed.is_empty() {
            return Err(LobbyError::EmptyDisplayName);
        }
        if trimmed.chars().count() > MAX_DISPLAY_NAME_CHARS {
            return Err(LobbyError::DisplayNameTooLong {
                max: MAX_DISPLAY_NAME_CHARS,
            });
        }
        if self.approved.contains_key(&participant) {
            return Err(LobbyError::AlreadyMember(participant));
        }
        if self
            .pending
            .iter()
            .any(|request| request.participant == participant)
        {
            return Err(LobbyError::AlreadyPending(participant));
        }

        let request = JoinRequest {
            participant: participant.clone(),
            display_name: trimmed.to_owned(),
            sequence: self.next_sequence,
        };
        self.next_sequence += 1;
        self.approved.insert(participant, request.clone());
        Ok(request)
    }

    /// Approves a pending request and returns it.
    pub fn approve(&mut self, participant: &ParticipantId) -> Result<JoinRequest, LobbyError> {
        let index = self
            .pending
            .iter()
            .position(|request| &request.participant == participant)
            .ok_or_else(|| LobbyError::NotPending(participant.clone()))?;
        let request = self.pending.remove(index);
        self.approved
            .insert(request.participant.clone(), request.clone());
        Ok(request)
    }

    /// Removes an approved member from the lobby and returns their join request.
    ///
    /// Pending requests are left untouched. Returns [`LobbyError::NotMember`] if the participant
    /// is not an approved member (including when they only have a pending request).
    pub fn remove_approved(
        &mut self,
        participant: &ParticipantId,
    ) -> Result<JoinRequest, LobbyError> {
        self.approved
            .remove(participant)
            .ok_or_else(|| LobbyError::NotMember(participant.clone()))
    }

    /// Rejects and removes a pending request, returning it.
    pub fn reject(&mut self, participant: &ParticipantId) -> Result<JoinRequest, LobbyError> {
        let index = self
            .pending
            .iter()
            .position(|request| &request.participant == participant)
            .ok_or_else(|| LobbyError::NotPending(participant.clone()))?;
        Ok(self.pending.remove(index))
    }

    /// Returns pending requests in arrival order.
    #[must_use]
    pub fn pending_requests(&self) -> &[JoinRequest] {
        &self.pending
    }

    /// Returns approved members in admission order (by request sequence).
    #[must_use]
    pub fn approved_members(&self) -> Vec<&JoinRequest> {
        let mut members: Vec<&JoinRequest> = self.approved.values().collect();
        members.sort_by_key(|request| request.sequence);
        members
    }

    /// Returns whether a participant is an approved member.
    #[must_use]
    pub fn is_approved(&self, participant: &ParticipantId) -> bool {
        self.approved.contains_key(participant)
    }

    /// Returns whether a participant has a pending request.
    #[must_use]
    pub fn is_pending(&self, participant: &ParticipantId) -> bool {
        self.pending
            .iter()
            .any(|request| &request.participant == participant)
    }

    /// Returns the number of pending requests.
    #[must_use]
    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    /// Returns the number of approved members.
    #[must_use]
    pub fn approved_count(&self) -> usize {
        self.approved.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pid(id: &str) -> ParticipantId {
        ParticipantId::new(id)
    }

    #[test]
    fn approval_required_queues_in_arrival_order_and_approves() {
        let mut lobby = Lobby::default();
        assert_eq!(lobby.policy(), JoinPolicy::ApprovalRequired);

        assert_eq!(
            lobby.request_join(pid("bob"), "  Bob  ").unwrap(),
            JoinOutcome::Pending
        );
        assert_eq!(
            lobby.request_join(pid("alice"), "Alice").unwrap(),
            JoinOutcome::Pending
        );
        assert!(lobby.is_pending(&pid("bob")));
        assert!(!lobby.is_approved(&pid("bob")));

        let pending = lobby.pending_requests();
        assert_eq!(pending.len(), 2);
        assert_eq!(pending[0].participant, pid("bob"));
        assert_eq!(pending[0].display_name, "Bob");
        assert_eq!(pending[0].sequence, 0);
        assert_eq!(pending[1].participant, pid("alice"));
        assert_eq!(pending[1].sequence, 1);

        let approved = lobby.approve(&pid("alice")).unwrap();
        assert_eq!(approved.participant, pid("alice"));
        assert!(lobby.is_approved(&pid("alice")));
        assert!(!lobby.is_pending(&pid("alice")));
        assert_eq!(lobby.pending_requests()[0].participant, pid("bob"));

        let approved = lobby.approve(&pid("bob")).unwrap();
        assert_eq!(approved.display_name, "Bob");
        let members = lobby.approved_members();
        // Request order: bob requested first (sequence 0), alice second (sequence 1).
        assert_eq!(members.len(), 2);
        assert_eq!(members[0].participant, pid("bob"));
        assert_eq!(members[1].participant, pid("alice"));
        assert_eq!(lobby.pending_count(), 0);
        assert_eq!(lobby.approved_count(), 2);
    }

    #[test]
    fn open_policy_admits_immediately_and_rejects_duplicates() {
        let mut lobby = Lobby::new(JoinPolicy::Open);
        assert_eq!(
            lobby.request_join(pid("alice"), "Alice").unwrap(),
            JoinOutcome::Admitted
        );
        assert!(lobby.is_approved(&pid("alice")));
        assert_eq!(lobby.pending_count(), 0);
        assert_eq!(
            lobby.request_join(pid("alice"), "Alice again").unwrap_err(),
            LobbyError::AlreadyMember(pid("alice"))
        );
    }

    #[test]
    fn add_approved_bypasses_policy_and_validates_input() {
        let mut lobby = Lobby::new(JoinPolicy::Closed);
        let host = lobby
            .add_approved(pid("host"), "  Host  ")
            .expect("trusted member is admitted");
        assert_eq!(host.participant, pid("host"));
        assert_eq!(host.display_name, "Host");
        assert!(lobby.is_approved(&pid("host")));
        assert_eq!(
            lobby.add_approved(pid("host"), "Host").unwrap_err(),
            LobbyError::AlreadyMember(pid("host"))
        );
        assert_eq!(
            lobby.add_approved(pid("other"), "   ").unwrap_err(),
            LobbyError::EmptyDisplayName
        );
        assert_eq!(
            lobby
                .add_approved(pid("other"), "x".repeat(MAX_DISPLAY_NAME_CHARS + 1))
                .unwrap_err(),
            LobbyError::DisplayNameTooLong {
                max: MAX_DISPLAY_NAME_CHARS
            }
        );
        // Existing pending requests are untouched.
        lobby.set_policy(JoinPolicy::ApprovalRequired);
        lobby.request_join(pid("guest"), "Guest").unwrap();
        assert_eq!(lobby.pending_count(), 1);
        lobby.add_approved(pid("host-2"), "Co-host").unwrap();
        assert_eq!(lobby.approved_count(), 2);
        assert_eq!(lobby.pending_count(), 1);
    }

    #[test]
    fn closed_lobby_refuses_and_reopening_works() {
        let mut lobby = Lobby::new(JoinPolicy::Closed);
        assert_eq!(
            lobby.request_join(pid("alice"), "Alice").unwrap_err(),
            LobbyError::LobbyClosed
        );
        assert_eq!(lobby.pending_count(), 0);
        assert_eq!(lobby.approved_count(), 0);

        lobby.set_policy(JoinPolicy::Open);
        assert_eq!(
            lobby.request_join(pid("alice"), "Alice").unwrap(),
            JoinOutcome::Admitted
        );
    }

    #[test]
    fn pending_duplicate_and_unknown_decisions_fail_explicitly() {
        let mut lobby = Lobby::new(JoinPolicy::ApprovalRequired);
        lobby.request_join(pid("alice"), "Alice").unwrap();
        assert_eq!(
            lobby.request_join(pid("alice"), "Alice").unwrap_err(),
            LobbyError::AlreadyPending(pid("alice"))
        );
        assert_eq!(
            lobby.approve(&pid("ghost")).unwrap_err(),
            LobbyError::NotPending(pid("ghost"))
        );
        assert_eq!(
            lobby.reject(&pid("ghost")).unwrap_err(),
            LobbyError::NotPending(pid("ghost"))
        );

        let rejected = lobby.reject(&pid("alice")).unwrap();
        assert_eq!(rejected.participant, pid("alice"));
        assert!(!lobby.is_pending(&pid("alice")));
        assert!(!lobby.is_approved(&pid("alice")));
        // A rejected guest may request again (bans are handled by moderation).
        assert_eq!(
            lobby.request_join(pid("alice"), "Alice").unwrap(),
            JoinOutcome::Pending
        );
    }

    #[test]
    fn display_names_are_validated_without_consuming_sequence() {
        let mut lobby = Lobby::new(JoinPolicy::Open);
        assert_eq!(
            lobby.request_join(pid("a"), "   ").unwrap_err(),
            LobbyError::EmptyDisplayName
        );
        let long = "x".repeat(MAX_DISPLAY_NAME_CHARS);
        assert_eq!(
            lobby
                .request_join(pid("b"), "x".repeat(MAX_DISPLAY_NAME_CHARS + 1))
                .unwrap_err(),
            LobbyError::DisplayNameTooLong {
                max: MAX_DISPLAY_NAME_CHARS
            }
        );
        assert_eq!(
            lobby.request_join(pid("c"), &long).unwrap(),
            JoinOutcome::Admitted
        );
        let members = lobby.approved_members();
        assert_eq!(members[0].sequence, 0);
        // Unicode scalar values, not bytes: 32 multibyte characters are accepted.
        let mut lobby = Lobby::new(JoinPolicy::Open);
        let emoji_name = "é".repeat(MAX_DISPLAY_NAME_CHARS);
        assert_eq!(
            lobby.request_join(pid("d"), emoji_name).unwrap(),
            JoinOutcome::Admitted
        );
    }

    #[test]
    fn remove_approved_member_returns_request_and_rejects_non_members() {
        let mut lobby = Lobby::new(JoinPolicy::ApprovalRequired);
        lobby.request_join(pid("pending"), "Pending").unwrap();
        lobby.set_policy(JoinPolicy::Open);
        lobby.request_join(pid("alice"), "Alice").unwrap();
        assert!(lobby.is_approved(&pid("alice")));
        assert!(lobby.is_pending(&pid("pending")));

        let removed = lobby.remove_approved(&pid("alice")).unwrap();
        assert_eq!(removed.participant, pid("alice"));
        assert_eq!(removed.display_name, "Alice");
        assert!(!lobby.is_approved(&pid("alice")));
        assert_eq!(lobby.approved_count(), 0);
        // Pending requests are untouched.
        assert!(lobby.is_pending(&pid("pending")));
        assert_eq!(lobby.pending_count(), 1);

        assert_eq!(
            lobby.remove_approved(&pid("alice")).unwrap_err(),
            LobbyError::NotMember(pid("alice"))
        );
        assert_eq!(
            lobby.remove_approved(&pid("pending")).unwrap_err(),
            LobbyError::NotMember(pid("pending"))
        );
        assert_eq!(
            lobby.remove_approved(&pid("ghost")).unwrap_err(),
            LobbyError::NotMember(pid("ghost"))
        );

        // A removed member may request to join again.
        assert_eq!(
            lobby.request_join(pid("alice"), "Alice").unwrap(),
            JoinOutcome::Admitted
        );
        assert!(lobby.is_approved(&pid("alice")));
    }
}
