//! Current-track-only skip motions and strict-majority voting.
//!
//! Rules:
//! - a motion is scoped to one concrete playback (`PlaybackId`) and can be opened immediately
//!   (the skip-vote grace period is disabled by default);
//! - eligible voters are the active participants snapshotted when the motion opens;
//! - each eligible voter may cast exactly one final vote (`Yes` or `No`);
//! - the motion passes as soon as `yes > eligible / 2`;
//! - it is rejected as soon as even all remaining unvoted participants voting `Yes` could not
//!   make `yes > eligible / 2`; non-votes therefore count as non-yes;
//! - an open motion expires when the track changes or a transition starts.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ids::{ParticipantId, PlaybackId};

/// Grace window configuration: `min(fixed_secs, fraction * track_duration)` when the track
/// duration is known, otherwise `fixed_secs`.
///
/// The default grace window is zero, so skip motions can open immediately after playback starts.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GraceWindow {
    /// Fixed grace in seconds (default 0 s).
    pub fixed_secs: f64,
    /// Fraction of the track duration (default 0.0, i.e. 0 %).
    pub fraction: f64,
}

impl Default for GraceWindow {
    fn default() -> Self {
        Self {
            fixed_secs: 0.0,
            fraction: 0.0,
        }
    }
}

impl GraceWindow {
    /// Validates and creates a grace window.
    pub fn new(fixed_secs: f64, fraction: f64) -> Result<Self, VoteError> {
        if !fixed_secs.is_finite() || fixed_secs < 0.0 {
            return Err(VoteError::InvalidGraceWindow);
        }
        if !fraction.is_finite() || !(0.0..=1.0).contains(&fraction) {
            return Err(VoteError::InvalidGraceWindow);
        }
        Ok(Self {
            fixed_secs,
            fraction,
        })
    }

    /// Computes the grace period in seconds for a track of `duration_secs` (if known).
    ///
    /// For unknown or non-positive durations the fixed grace is used.
    #[must_use]
    pub fn for_track(&self, duration_secs: Option<f64>) -> f64 {
        match duration_secs {
            Some(duration) if duration.is_finite() && duration > 0.0 => {
                self.fixed_secs.min(duration * self.fraction)
            }
            _ => self.fixed_secs,
        }
    }
}

/// The two ballot choices. Non-votes count as non-yes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipVoteChoice {
    /// Voter wants to skip the current playback.
    Yes,
    /// Voter wants to keep the current playback.
    No,
}

/// Lifecycle state of a skip motion.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoteOutcome {
    /// Voting is still open.
    Open,
    /// Strict majority of eligible voters voted yes.
    Passed,
    /// Reaching a strict majority is no longer mathematically possible.
    Rejected,
    /// The playback ended, the track changed or a transition started before resolution.
    Expired,
}

impl VoteOutcome {
    /// Returns `true` when no further vote can change the outcome.
    #[must_use]
    pub fn is_final(self) -> bool {
        !matches!(self, Self::Open)
    }
}

/// Errors returned by skip-motion operations.
#[derive(Clone, Debug, Error, PartialEq)]
pub enum VoteError {
    /// No active participant was provided when opening the motion.
    #[error("at least one active participant is required to open a skip motion")]
    NoEligibleVoters,

    /// Grace window values are invalid.
    #[error("invalid grace window")]
    InvalidGraceWindow,

    /// Elapsed playback time is negative or not finite.
    #[error("invalid elapsed playback time")]
    InvalidElapsed,

    /// Track duration is negative or not finite.
    #[error("invalid track duration")]
    InvalidDuration,

    /// Kept for backward compatibility; the grace period is disabled and this is never returned.
    #[error("skip motion cannot open during the grace period ({remaining_secs:.1}s remaining)")]
    GracePeriodActive {
        /// Seconds still required before a motion may open.
        remaining_secs: f64,
    },

    /// The motion is already passed, rejected or expired.
    #[error("skip motion is closed: {0:?}")]
    MotionClosed(VoteOutcome),

    /// The voter was not part of the active-participant snapshot.
    #[error("voter is not eligible: {0}")]
    IneligibleVoter(ParticipantId),

    /// Ballots are final: this voter already voted.
    #[error("voter already voted: {0}")]
    AlreadyVoted(ParticipantId),
}

/// A skip motion scoped to one concrete playback.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SkipMotion {
    playback_id: PlaybackId,
    required_grace_secs: f64,
    eligible_voters: BTreeSet<ParticipantId>,
    votes: BTreeMap<ParticipantId, SkipVoteChoice>,
    outcome: VoteOutcome,
}

impl SkipMotion {
    /// Opens a skip motion for the given playback immediately.
    ///
    /// `eligible_voters` is the snapshot of active participants at opening time. It must not
    /// be empty. The returned motion is `Open`. The grace period is disabled: `elapsed_secs`
    /// is still validated, but no grace wait is enforced and `required_grace_secs` is always
    /// `0.0`. The `grace` parameter is retained for API compatibility and ignored.
    pub fn open(
        playback_id: PlaybackId,
        elapsed_secs: f64,
        track_duration_secs: Option<f64>,
        eligible_voters: BTreeSet<ParticipantId>,
        _grace: GraceWindow,
    ) -> Result<Self, VoteError> {
        if !elapsed_secs.is_finite() || elapsed_secs < 0.0 {
            return Err(VoteError::InvalidElapsed);
        }
        if let Some(duration) = track_duration_secs
            && (!duration.is_finite() || duration < 0.0)
        {
            return Err(VoteError::InvalidDuration);
        }
        if eligible_voters.is_empty() {
            return Err(VoteError::NoEligibleVoters);
        }

        Ok(Self {
            playback_id,
            required_grace_secs: 0.0,
            eligible_voters,
            votes: BTreeMap::new(),
            outcome: VoteOutcome::Open,
        })
    }

    /// Casts a final vote and returns the resulting outcome.
    ///
    /// Returns [`VoteError::AlreadyVoted`] if the voter already voted, [`VoteError::IneligibleVoter`]
    /// if the voter is not in the active snapshot, and [`VoteError::MotionClosed`] if the motion
    /// is no longer open.
    pub fn cast_vote(
        &mut self,
        voter: &ParticipantId,
        choice: SkipVoteChoice,
    ) -> Result<VoteOutcome, VoteError> {
        if self.outcome != VoteOutcome::Open {
            return Err(VoteError::MotionClosed(self.outcome));
        }
        if !self.eligible_voters.contains(voter) {
            return Err(VoteError::IneligibleVoter(voter.clone()));
        }
        if self.votes.contains_key(voter) {
            return Err(VoteError::AlreadyVoted(voter.clone()));
        }

        self.votes.insert(voter.clone(), choice);

        let active = self.eligible_voters.len();
        let yes = self.yes_votes();
        let remaining = active - self.votes.len();

        if yes * 2 > active {
            self.outcome = VoteOutcome::Passed;
        } else if (yes + remaining) * 2 <= active {
            self.outcome = VoteOutcome::Rejected;
        }

        Ok(self.outcome)
    }

    /// Expires an open motion because the playback ended, the track changed or a transition
    /// started. Closed motions keep their outcome.
    pub fn expire(&mut self) -> VoteOutcome {
        if self.outcome == VoteOutcome::Open {
            self.outcome = VoteOutcome::Expired;
        }
        self.outcome
    }

    /// Expires an open motion when `current_playback` is not the motion's playback.
    pub fn on_playback_change(&mut self, current_playback: &PlaybackId) -> VoteOutcome {
        if self.outcome == VoteOutcome::Open && current_playback != &self.playback_id {
            self.outcome = VoteOutcome::Expired;
        }
        self.outcome
    }

    /// Returns the current outcome.
    #[must_use]
    pub fn outcome(&self) -> VoteOutcome {
        self.outcome
    }

    /// Returns whether the motion is still open.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.outcome == VoteOutcome::Open
    }

    /// Returns the playback this motion is scoped to.
    #[must_use]
    pub fn playback_id(&self) -> &PlaybackId {
        &self.playback_id
    }

    /// Returns the grace period required before opening, in seconds.
    #[must_use]
    pub fn required_grace_secs(&self) -> f64 {
        self.required_grace_secs
    }

    /// Returns the number of eligible voters.
    #[must_use]
    pub fn eligible_count(&self) -> usize {
        self.eligible_voters.len()
    }

    /// Returns the number of yes votes cast so far.
    #[must_use]
    pub fn yes_votes(&self) -> usize {
        self.votes
            .values()
            .filter(|choice| **choice == SkipVoteChoice::Yes)
            .count()
    }

    /// Returns the number of no votes cast so far.
    #[must_use]
    pub fn no_votes(&self) -> usize {
        self.votes
            .values()
            .filter(|choice| **choice == SkipVoteChoice::No)
            .count()
    }

    /// Returns the number of votes cast so far.
    #[must_use]
    pub fn votes_cast(&self) -> usize {
        self.votes.len()
    }

    /// Returns the ballot of a voter, if any.
    #[must_use]
    pub fn vote_of(&self, voter: &ParticipantId) -> Option<SkipVoteChoice> {
        self.votes.get(voter).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn voters(ids: &[&str]) -> BTreeSet<ParticipantId> {
        ids.iter().map(|id| ParticipantId::new(*id)).collect()
    }

    fn open_motion(active: &[&str]) -> SkipMotion {
        SkipMotion::open(
            PlaybackId::new("pb-1"),
            0.0,
            Some(180.0),
            voters(active),
            GraceWindow::default(),
        )
        .expect("motion opens")
    }

    #[test]
    fn default_grace_window_is_zero() {
        let grace = GraceWindow::default();
        assert_eq!(grace.fixed_secs, 0.0);
        assert_eq!(grace.fraction, 0.0);
        assert!((grace.for_track(None) - 0.0).abs() < f64::EPSILON);
        assert!((grace.for_track(Some(60.0)) - 0.0).abs() < f64::EPSILON);
        assert!((grace.for_track(Some(180.0)) - 0.0).abs() < f64::EPSILON);
        assert!((grace.for_track(Some(600.0)) - 0.0).abs() < f64::EPSILON);
        assert!((grace.for_track(Some(0.0)) - 0.0).abs() < f64::EPSILON);
    }

    #[test]
    fn grace_window_uses_min_of_fixed_and_fraction() {
        let grace = GraceWindow::new(30.0, 0.20).expect("valid grace window");
        assert!((grace.for_track(None) - 30.0).abs() < f64::EPSILON);
        assert!((grace.for_track(Some(60.0)) - 12.0).abs() < f64::EPSILON);
        assert!((grace.for_track(Some(180.0)) - 30.0).abs() < f64::EPSILON);
        assert!((grace.for_track(Some(600.0)) - 30.0).abs() < f64::EPSILON);
        assert!((grace.for_track(Some(0.0)) - 30.0).abs() < f64::EPSILON);
    }

    #[test]
    fn motion_opens_immediately_at_elapsed_zero() {
        let motion = SkipMotion::open(
            PlaybackId::new("pb-1"),
            0.0,
            Some(180.0),
            voters(&["alice", "bob"]),
            GraceWindow::default(),
        )
        .expect("motion opens without grace wait");
        assert_eq!(motion.outcome(), VoteOutcome::Open);
        assert_eq!(motion.required_grace_secs(), 0.0);

        let motion = SkipMotion::open(
            PlaybackId::new("pb-1"),
            0.0,
            Some(180.0),
            voters(&["alice", "bob"]),
            GraceWindow::new(30.0, 0.2).expect("valid grace window"),
        )
        .expect("grace period is ignored for opening");
        assert_eq!(motion.required_grace_secs(), 0.0);
    }

    #[test]
    fn motion_open_validates_voters_and_inputs() {
        assert_eq!(
            SkipMotion::open(
                PlaybackId::new("pb-1"),
                60.0,
                None,
                BTreeSet::new(),
                GraceWindow::default(),
            )
            .unwrap_err(),
            VoteError::NoEligibleVoters
        );
        assert_eq!(
            SkipMotion::open(
                PlaybackId::new("pb-1"),
                -1.0,
                None,
                voters(&["alice"]),
                GraceWindow::default(),
            )
            .unwrap_err(),
            VoteError::InvalidElapsed
        );
        assert_eq!(
            SkipMotion::open(
                PlaybackId::new("pb-1"),
                60.0,
                Some(-3.0),
                voters(&["alice"]),
                GraceWindow::default(),
            )
            .unwrap_err(),
            VoteError::InvalidDuration
        );
        assert_eq!(
            GraceWindow::new(-1.0, 0.2).unwrap_err(),
            VoteError::InvalidGraceWindow
        );
        assert_eq!(
            GraceWindow::new(30.0, 1.5).unwrap_err(),
            VoteError::InvalidGraceWindow
        );
    }

    #[test]
    fn majority_passes_a_three_voter_motion_before_all_votes() {
        let mut motion = open_motion(&["alice", "bob", "carol"]);
        assert_eq!(
            motion
                .cast_vote(&ParticipantId::new("alice"), SkipVoteChoice::Yes)
                .unwrap(),
            VoteOutcome::Open
        );
        assert_eq!(
            motion
                .cast_vote(&ParticipantId::new("bob"), SkipVoteChoice::Yes)
                .unwrap(),
            VoteOutcome::Passed
        );
        assert!(motion.outcome().is_final());
        assert_eq!(
            motion
                .cast_vote(&ParticipantId::new("carol"), SkipVoteChoice::No)
                .unwrap_err(),
            VoteError::MotionClosed(VoteOutcome::Passed)
        );
    }

    #[test]
    fn tie_does_not_pass_and_unreachable_majority_rejects_early() {
        let mut motion = open_motion(&["alice", "bob", "carol", "dave"]);
        motion
            .cast_vote(&ParticipantId::new("alice"), SkipVoteChoice::Yes)
            .unwrap();
        // 2 yes of 4 is not a strict majority, and two voters remain: still open.
        assert_eq!(
            motion
                .cast_vote(&ParticipantId::new("bob"), SkipVoteChoice::No)
                .unwrap(),
            VoteOutcome::Open
        );
        assert_eq!(motion.yes_votes(), 1);
        assert_eq!(motion.no_votes(), 1);
        assert_eq!(motion.votes_cast(), 2);

        let mut motion = open_motion(&["alice", "bob", "carol", "dave"]);
        motion
            .cast_vote(&ParticipantId::new("alice"), SkipVoteChoice::No)
            .unwrap();
        assert_eq!(
            motion
                .cast_vote(&ParticipantId::new("bob"), SkipVoteChoice::No)
                .unwrap(),
            VoteOutcome::Rejected
        );
        assert_eq!(motion.outcome(), VoteOutcome::Rejected);
    }

    #[test]
    fn two_yes_two_no_is_rejected_only_when_all_voted() {
        let mut motion = open_motion(&["alice", "bob", "carol", "dave"]);
        assert_eq!(
            motion
                .cast_vote(&ParticipantId::new("alice"), SkipVoteChoice::Yes)
                .unwrap(),
            VoteOutcome::Open
        );
        assert_eq!(
            motion
                .cast_vote(&ParticipantId::new("bob"), SkipVoteChoice::Yes)
                .unwrap(),
            VoteOutcome::Open
        );
        assert_eq!(
            motion
                .cast_vote(&ParticipantId::new("carol"), SkipVoteChoice::No)
                .unwrap(),
            VoteOutcome::Open
        );
        assert_eq!(
            motion
                .cast_vote(&ParticipantId::new("dave"), SkipVoteChoice::No)
                .unwrap(),
            VoteOutcome::Rejected
        );
    }

    #[test]
    fn ineligible_and_duplicate_voters_are_rejected() {
        let mut motion = open_motion(&["alice", "bob"]);
        assert_eq!(
            motion
                .cast_vote(&ParticipantId::new("carol"), SkipVoteChoice::Yes)
                .unwrap_err(),
            VoteError::IneligibleVoter(ParticipantId::new("carol"))
        );
        motion
            .cast_vote(&ParticipantId::new("alice"), SkipVoteChoice::Yes)
            .unwrap();
        assert_eq!(
            motion
                .cast_vote(&ParticipantId::new("alice"), SkipVoteChoice::No)
                .unwrap_err(),
            VoteError::AlreadyVoted(ParticipantId::new("alice"))
        );
        assert_eq!(
            motion.vote_of(&ParticipantId::new("alice")),
            Some(SkipVoteChoice::Yes)
        );
    }

    #[test]
    fn motion_expires_on_track_change_only_while_open() {
        let mut motion = open_motion(&["alice", "bob"]);
        motion
            .cast_vote(&ParticipantId::new("alice"), SkipVoteChoice::Yes)
            .unwrap();
        assert_eq!(
            motion.on_playback_change(&PlaybackId::new("pb-1")),
            VoteOutcome::Open
        );
        assert_eq!(
            motion.on_playback_change(&PlaybackId::new("pb-2")),
            VoteOutcome::Expired
        );
        assert!(motion.outcome().is_final());

        let mut passed = open_motion(&["alice"]);
        passed
            .cast_vote(&ParticipantId::new("alice"), SkipVoteChoice::Yes)
            .unwrap();
        assert_eq!(passed.expire(), VoteOutcome::Passed);
    }

    #[test]
    fn single_voter_decides_immediately() {
        let mut motion = open_motion(&["alice"]);
        assert_eq!(
            motion
                .cast_vote(&ParticipantId::new("alice"), SkipVoteChoice::No)
                .unwrap(),
            VoteOutcome::Rejected
        );
        let mut motion = open_motion(&["alice"]);
        assert_eq!(
            motion
                .cast_vote(&ParticipantId::new("alice"), SkipVoteChoice::Yes)
                .unwrap(),
            VoteOutcome::Passed
        );
    }
}
