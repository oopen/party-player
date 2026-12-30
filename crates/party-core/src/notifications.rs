//! Pure notification preferences and domain-event-to-draft mapping.
//!
//! These rules contain no I/O, clocks or UI state so the Master can apply them deterministically
//! and tests can assert every event mapping without a running server.

use serde::{Deserialize, Serialize};

use crate::events::{
    DomainEvent, DomainEventKind, REMOVAL_REASON_HOST_REMOVED,
    REMOVAL_REASON_OFFLINE_GRACE_EXPIRED, SKIP_REJECTION_REASON_EXPIRED,
    SKIP_REJECTION_REASON_REJECTED,
};

/// Notification category used for preferences and filters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationCategory {
    /// Guest join requests, approvals, offline/quit/removed transitions.
    GuestPresence,
    /// Skip vote opened, passed, rejected or expired transitions.
    SkipVotes,
    /// Track liked and unliked toggles.
    Likes,
    /// Queue-empty and auto-fill notifications.
    Queue,
}

impl NotificationCategory {
    /// Maps a domain event kind to its notification category.
    #[must_use]
    pub fn from_event_kind(kind: &DomainEventKind) -> Self {
        match kind {
            DomainEventKind::GuestJoinRequested
            | DomainEventKind::GuestJoinApproved
            | DomainEventKind::GuestOffline
            | DomainEventKind::GuestQuit
            | DomainEventKind::GuestRemoved { .. } => Self::GuestPresence,
            DomainEventKind::SkipVoteOpened { .. }
            | DomainEventKind::SkipVotePassed { .. }
            | DomainEventKind::SkipVoteRejected { .. } => Self::SkipVotes,
            DomainEventKind::TrackLiked { .. } | DomainEventKind::TrackUnliked { .. } => {
                Self::Likes
            }
        }
    }
}

/// Host notification preferences persisted in Master settings.
///
/// Missing fields deserialize from the defaults (all categories enabled, master mute off) so
/// older settings files remain valid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationPreferences {
    /// Master mute / do-not-disturb toggle.
    pub master_muted: bool,
    /// Whether guest presence and join notifications are enabled.
    pub guest_presence: bool,
    /// Whether skip vote notifications are enabled.
    pub skip_votes: bool,
    /// Whether track like/unlike notifications are enabled.
    pub likes: bool,
    /// Whether queue-empty and auto-fill notifications are enabled (default enabled).
    pub queue: bool,
}

impl Default for NotificationPreferences {
    fn default() -> Self {
        Self {
            master_muted: false,
            guest_presence: true,
            skip_votes: true,
            likes: true,
            queue: true,
        }
    }
}

impl NotificationPreferences {
    /// Returns whether a toast is allowed for the given category.
    ///
    /// Master mute suppresses all toasts while preserving the per-category history flags;
    /// [`NotificationPreferences::category_enabled`] reports only the per-category toggle.
    #[must_use]
    pub fn allows_toast(&self, category: NotificationCategory) -> bool {
        !self.master_muted && self.category_enabled(category)
    }

    /// Returns whether the given category is enabled (independent of master mute).
    #[must_use]
    pub fn category_enabled(&self, category: NotificationCategory) -> bool {
        match category {
            NotificationCategory::GuestPresence => self.guest_presence,
            NotificationCategory::SkipVotes => self.skip_votes,
            NotificationCategory::Likes => self.likes,
            NotificationCategory::Queue => self.queue,
        }
    }

    /// Enables or disables a category without changing master mute.
    pub fn set_category(&mut self, category: NotificationCategory, enabled: bool) {
        match category {
            NotificationCategory::GuestPresence => self.guest_presence = enabled,
            NotificationCategory::SkipVotes => self.skip_votes = enabled,
            NotificationCategory::Likes => self.likes = enabled,
            NotificationCategory::Queue => self.queue = enabled,
        }
    }
}

/// Human-readable notification payload derived from a domain event.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationDraft {
    /// Notification category.
    pub category: NotificationCategory,
    /// Grouping/coalescing key for related events.
    pub group_key: String,
    /// Short notification title.
    pub title: String,
    /// Human-readable detail line.
    pub detail: String,
    /// Presentation tone key (`info`, `success`, `warning`, ...).
    pub tone: String,
}

impl DomainEvent {
    /// Returns the notification category for this event.
    #[must_use]
    pub fn category(&self) -> NotificationCategory {
        NotificationCategory::from_event_kind(&self.kind)
    }
}

/// Reserved host participant identifier used to suppress self-action notification echoes.
const HOST_PARTICIPANT_ID: &str = "host";

/// Returns whether a domain event is actionable or exceptional enough to surface as a toast.
///
/// Durable notification history still records every event and keeps existing categories and
/// preferences; this narrower policy only decides toast eligibility (FR-020):
/// - actionable join requests are toast-worthy;
/// - skip votes opened by a guest are toast-worthy (host-opened/self-opened motions are not);
/// - routine approvals, offline/quit/removed chatter, likes and pass/reject/expired results stay
///   in durable history without firing a toast.
#[must_use]
pub fn is_toast_worthy(event: &DomainEvent) -> bool {
    match &event.kind {
        DomainEventKind::GuestJoinRequested => true,
        DomainEventKind::SkipVoteOpened { .. } => event.actor.as_ref().is_some_and(|actor| {
            let participant = actor.participant.trim();
            !participant.is_empty() && participant != HOST_PARTICIPANT_ID
        }),
        DomainEventKind::GuestJoinApproved
        | DomainEventKind::GuestOffline
        | DomainEventKind::GuestQuit
        | DomainEventKind::GuestRemoved { .. }
        | DomainEventKind::SkipVotePassed { .. }
        | DomainEventKind::SkipVoteRejected { .. }
        | DomainEventKind::TrackLiked { .. }
        | DomainEventKind::TrackUnliked { .. } => false,
    }
}

/// Returns whether a domain event should surface as a toast under `preferences`.
///
/// Combines category/master-mute preferences with [`is_toast_worthy`]. History and category
/// toggles are unaffected by this narrower toast policy.
#[must_use]
pub fn toast_eligible(event: &DomainEvent, preferences: &NotificationPreferences) -> bool {
    preferences.allows_toast(event.category()) && is_toast_worthy(event)
}

fn actor_label(event: &DomainEvent) -> String {
    match &event.actor {
        Some(actor) => actor
            .display_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map_or_else(|| actor.participant.clone(), str::to_owned),
        None => "A guest".to_owned(),
    }
}

fn actor_participant(event: &DomainEvent) -> &str {
    event
        .actor
        .as_ref()
        .map_or("unknown", |actor| actor.participant.as_str())
}

fn track_label_from_event_track(event: &DomainEvent) -> Option<String> {
    let track = event.track.as_ref()?;
    if let Some(title) = track
        .title
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty())
    {
        return Some(title.to_owned());
    }
    let provider = track.provider.trim();
    let source_id = track.source_id.trim();
    match (provider.is_empty(), source_id.is_empty()) {
        (true, true) => None,
        (true, false) => Some(source_id.to_owned()),
        (false, true) => Some(provider.to_owned()),
        (false, false) => Some(format!("{provider}:{source_id}")),
    }
}

fn track_key_label(provider: &str, source_id: &str) -> Option<String> {
    let provider = provider.trim();
    let source_id = source_id.trim();
    match (provider.is_empty(), source_id.is_empty()) {
        (true, true) => None,
        (true, false) => Some(source_id.to_owned()),
        (false, true) => Some(provider.to_owned()),
        (false, false) => Some(format!("{provider}:{source_id}")),
    }
}

fn track_label_for_event(
    event: &DomainEvent,
    provider: Option<&str>,
    source_id: Option<&str>,
    playback_id: Option<&str>,
) -> String {
    if let Some(label) = track_label_from_event_track(event) {
        return label;
    }
    if let (Some(provider), Some(source_id)) = (provider, source_id)
        && let Some(label) = track_key_label(provider, source_id)
    {
        return label;
    }
    if let Some(playback_id) = playback_id.filter(|id| !id.trim().is_empty()) {
        return format!("the current track ({playback_id})");
    }
    "the track".to_owned()
}

fn group_key_for(event: &DomainEvent) -> String {
    match &event.kind {
        DomainEventKind::GuestJoinRequested | DomainEventKind::GuestJoinApproved => {
            format!("join:{}", actor_participant(event))
        }
        DomainEventKind::GuestOffline
        | DomainEventKind::GuestQuit
        | DomainEventKind::GuestRemoved { .. } => {
            format!("presence:{}", actor_participant(event))
        }
        DomainEventKind::SkipVoteOpened { playback_id, .. }
        | DomainEventKind::SkipVotePassed { playback_id, .. }
        | DomainEventKind::SkipVoteRejected { playback_id, .. } => {
            format!("skip:{playback_id}")
        }
        DomainEventKind::TrackLiked {
            provider,
            source_id,
            ..
        }
        | DomainEventKind::TrackUnliked {
            provider,
            source_id,
            ..
        } => {
            format!("like:{}:{}", provider.trim(), source_id.trim())
        }
    }
}

/// Builds a human-readable notification draft from a domain event.
///
/// Actor labels prefer the display name and fall back to the participant identifier. Track labels
/// prefer the attached track title and fall back to `provider:source_id` or the playback id.
#[must_use]
pub fn draft_from_domain_event(event: &DomainEvent) -> NotificationDraft {
    let category = NotificationCategory::from_event_kind(&event.kind);
    let group_key = group_key_for(event);
    let actor = actor_label(event);
    let (title, detail, tone) = match &event.kind {
        DomainEventKind::GuestJoinRequested => (
            "Join request".to_owned(),
            format!("{actor} wants to join"),
            "info",
        ),
        DomainEventKind::GuestJoinApproved => (
            "Guest joined".to_owned(),
            format!("{actor} joined the party"),
            "success",
        ),
        DomainEventKind::GuestOffline => (
            "Guest offline".to_owned(),
            format!("{actor} is offline"),
            "warning",
        ),
        DomainEventKind::GuestQuit => (
            "Guest left".to_owned(),
            format!("{actor} left the party"),
            "info",
        ),
        DomainEventKind::GuestRemoved { reason } => {
            let detail = match reason.as_str() {
                REMOVAL_REASON_HOST_REMOVED => format!("{actor} was removed by the host"),
                REMOVAL_REASON_OFFLINE_GRACE_EXPIRED => {
                    format!("{actor} was removed after 15 minutes offline")
                }
                other if other.trim().is_empty() => format!("{actor} was removed"),
                other => format!("{actor} was removed ({other})"),
            };
            ("Guest removed".to_owned(), detail, "warning")
        }
        DomainEventKind::SkipVoteOpened {
            playback_id,
            eligible_voters,
        } => {
            let track = track_label_for_event(event, None, None, Some(playback_id));
            let detail = if event.actor.is_some() {
                format!("{actor} wants to skip {track}")
            } else {
                format!("Voting is open to skip {track} ({eligible_voters} eligible)")
            };
            ("Skip vote opened".to_owned(), detail, "info")
        }
        DomainEventKind::SkipVotePassed {
            playback_id,
            yes_votes,
            no_votes,
            eligible_voters,
        } => {
            let track = track_label_for_event(event, None, None, Some(playback_id));
            (
                "Skip vote passed".to_owned(),
                format!(
                    "{track} will be skipped ({yes_votes} yes, {no_votes} no, {eligible_voters} eligible)"
                ),
                "success",
            )
        }
        DomainEventKind::SkipVoteRejected {
            playback_id,
            reason,
        } => {
            let track = track_label_for_event(event, None, None, Some(playback_id));
            let detail = match reason.as_str() {
                SKIP_REJECTION_REASON_EXPIRED => format!("The skip vote for {track} expired"),
                SKIP_REJECTION_REASON_REJECTED => {
                    format!("The skip vote for {track} was rejected")
                }
                other if other.trim().is_empty() => {
                    format!("The skip vote for {track} was rejected")
                }
                other => format!("The skip vote for {track} was rejected ({other})"),
            };
            ("Skip vote rejected".to_owned(), detail, "info")
        }
        DomainEventKind::TrackLiked {
            provider,
            source_id,
            ..
        } => {
            let track = track_label_for_event(event, Some(provider), Some(source_id), None);
            (
                "Track liked".to_owned(),
                format!("{actor} liked {track}"),
                "success",
            )
        }
        DomainEventKind::TrackUnliked {
            provider,
            source_id,
            ..
        } => {
            let track = track_label_for_event(event, Some(provider), Some(source_id), None);
            (
                "Track unliked".to_owned(),
                format!("{actor} unliked {track}"),
                "info",
            )
        }
    };
    NotificationDraft {
        category,
        group_key,
        title,
        detail,
        tone: tone.to_owned(),
    }
}

/// Builds a queue-empty notification draft, optionally naming the auto-filled track/artist.
#[must_use]
pub fn draft_queue_notification(
    group_key: impl Into<String>,
    auto_filled: Option<(&str, Option<&str>)>,
) -> NotificationDraft {
    let detail = match auto_filled {
        Some((title, artist)) => {
            let title = title.trim();
            let title = if title.is_empty() {
                "an untitled track"
            } else {
                title
            };
            match artist.map(str::trim).filter(|name| !name.is_empty()) {
                Some(artist) => format!("Auto-filled {title} by {artist}"),
                None => format!("Auto-filled {title}"),
            }
        }
        None => "No eligible track was found to auto-fill the queue.".to_owned(),
    };
    NotificationDraft {
        category: NotificationCategory::Queue,
        group_key: group_key.into(),
        title: "Queue empty".to_owned(),
        detail,
        tone: "info".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn actor_event(kind: DomainEventKind) -> DomainEvent {
        DomainEvent::new(100, kind).with_actor("p-1", Some("Alice".to_owned()))
    }

    #[test]
    fn every_event_kind_maps_to_category_group_title_and_detail() {
        let join_request =
            draft_from_domain_event(&actor_event(DomainEventKind::GuestJoinRequested));
        assert_eq!(join_request.category, NotificationCategory::GuestPresence);
        assert_eq!(join_request.title, "Join request");
        assert_eq!(join_request.detail, "Alice wants to join");
        assert_eq!(join_request.group_key, "join:p-1");

        let join_approved =
            draft_from_domain_event(&actor_event(DomainEventKind::GuestJoinApproved));
        assert_eq!(join_approved.category, NotificationCategory::GuestPresence);
        assert_eq!(join_approved.title, "Guest joined");
        assert_eq!(join_approved.detail, "Alice joined the party");
        assert_eq!(join_approved.group_key, "join:p-1");

        let offline = draft_from_domain_event(&actor_event(DomainEventKind::GuestOffline));
        assert_eq!(offline.category, NotificationCategory::GuestPresence);
        assert_eq!(offline.title, "Guest offline");
        assert_eq!(offline.detail, "Alice is offline");
        assert_eq!(offline.group_key, "presence:p-1");

        let quit = draft_from_domain_event(&actor_event(DomainEventKind::GuestQuit));
        assert_eq!(quit.category, NotificationCategory::GuestPresence);
        assert_eq!(quit.title, "Guest left");
        assert_eq!(quit.detail, "Alice left the party");
        assert_eq!(quit.group_key, "presence:p-1");

        let host_removed = draft_from_domain_event(&actor_event(DomainEventKind::GuestRemoved {
            reason: REMOVAL_REASON_HOST_REMOVED.to_owned(),
        }));
        assert_eq!(host_removed.category, NotificationCategory::GuestPresence);
        assert_eq!(host_removed.title, "Guest removed");
        assert_eq!(host_removed.detail, "Alice was removed by the host");
        assert_eq!(host_removed.group_key, "presence:p-1");

        let grace_removed = draft_from_domain_event(&actor_event(DomainEventKind::GuestRemoved {
            reason: REMOVAL_REASON_OFFLINE_GRACE_EXPIRED.to_owned(),
        }));
        assert_eq!(grace_removed.title, "Guest removed");
        assert_eq!(
            grace_removed.detail,
            "Alice was removed after 15 minutes offline"
        );
        assert_eq!(grace_removed.group_key, "presence:p-1");

        let custom_removed = draft_from_domain_event(&actor_event(DomainEventKind::GuestRemoved {
            reason: "moderation".to_owned(),
        }));
        assert_eq!(custom_removed.detail, "Alice was removed (moderation)");
    }

    #[test]
    fn skip_vote_drafts_include_track_title_and_playback_group_key() {
        let opened = draft_from_domain_event(
            &DomainEvent::new(
                100,
                DomainEventKind::SkipVoteOpened {
                    playback_id: "playback-1".to_owned(),
                    eligible_voters: 3,
                },
            )
            .with_actor("p-1", Some("Alice".to_owned()))
            .with_track("youtube", "vid-1", Some("Song".to_owned())),
        );
        assert_eq!(opened.category, NotificationCategory::SkipVotes);
        assert_eq!(opened.title, "Skip vote opened");
        assert_eq!(opened.detail, "Alice wants to skip Song");
        assert_eq!(opened.group_key, "skip:playback-1");

        let host_opened = draft_from_domain_event(
            &DomainEvent::new(
                100,
                DomainEventKind::SkipVoteOpened {
                    playback_id: "playback-1".to_owned(),
                    eligible_voters: 3,
                },
            )
            .with_track("youtube", "vid-1", Some("Song".to_owned())),
        );
        assert_eq!(host_opened.category, NotificationCategory::SkipVotes);
        assert_eq!(host_opened.title, "Skip vote opened");
        assert_eq!(
            host_opened.detail,
            "Voting is open to skip Song (3 eligible)"
        );
        assert_eq!(host_opened.group_key, "skip:playback-1");

        let passed = draft_from_domain_event(
            &DomainEvent::new(
                101,
                DomainEventKind::SkipVotePassed {
                    playback_id: "playback-1".to_owned(),
                    yes_votes: 2,
                    no_votes: 1,
                    eligible_voters: 3,
                },
            )
            .with_track("youtube", "vid-1", Some("Song".to_owned())),
        );
        assert_eq!(passed.category, NotificationCategory::SkipVotes);
        assert_eq!(passed.title, "Skip vote passed");
        assert!(passed.detail.contains("Song"));
        assert!(passed.detail.contains("2 yes, 1 no, 3 eligible"));
        assert_eq!(passed.group_key, "skip:playback-1");

        let rejected = draft_from_domain_event(
            &DomainEvent::new(
                102,
                DomainEventKind::SkipVoteRejected {
                    playback_id: "playback-1".to_owned(),
                    reason: SKIP_REJECTION_REASON_REJECTED.to_owned(),
                },
            )
            .with_track("youtube", "vid-1", Some("Song".to_owned())),
        );
        assert_eq!(rejected.category, NotificationCategory::SkipVotes);
        assert_eq!(rejected.title, "Skip vote rejected");
        assert_eq!(rejected.detail, "The skip vote for Song was rejected");
        assert_eq!(rejected.group_key, "skip:playback-1");

        let expired = draft_from_domain_event(
            &DomainEvent::new(
                103,
                DomainEventKind::SkipVoteRejected {
                    playback_id: "playback-1".to_owned(),
                    reason: SKIP_REJECTION_REASON_EXPIRED.to_owned(),
                },
            )
            .with_track("youtube", "vid-1", Some("Song".to_owned())),
        );
        assert_eq!(expired.detail, "The skip vote for Song expired");
        assert_eq!(expired.group_key, "skip:playback-1");
    }

    #[test]
    fn like_and_unlike_drafts_share_group_key_and_use_title_fallback() {
        let liked = draft_from_domain_event(
            &actor_event(DomainEventKind::TrackLiked {
                provider: "youtube".to_owned(),
                source_id: "vid-1".to_owned(),
                like_count: 2,
            })
            .with_track("youtube", "vid-1", Some("Favorite Song".to_owned())),
        );
        assert_eq!(liked.category, NotificationCategory::Likes);
        assert_eq!(liked.title, "Track liked");
        assert_eq!(liked.detail, "Alice liked Favorite Song");
        assert_eq!(liked.group_key, "like:youtube:vid-1");

        let unliked = draft_from_domain_event(
            &actor_event(DomainEventKind::TrackUnliked {
                provider: "youtube".to_owned(),
                source_id: "vid-1".to_owned(),
                like_count: 1,
            })
            .with_track("youtube", "vid-1", None),
        );
        assert_eq!(unliked.category, NotificationCategory::Likes);
        assert_eq!(unliked.title, "Track unliked");
        assert_eq!(unliked.detail, "Alice unliked youtube:vid-1");
        assert_eq!(unliked.group_key, liked.group_key);

        let no_track = draft_from_domain_event(&actor_event(DomainEventKind::TrackLiked {
            provider: "soundcloud".to_owned(),
            source_id: "sc-7".to_owned(),
            like_count: 1,
        }));
        assert_eq!(no_track.detail, "Alice liked soundcloud:sc-7");
    }

    #[test]
    fn actor_and_track_fallbacks_handle_missing_or_blank_context() {
        let participant_fallback = draft_from_domain_event(
            &DomainEvent::new(1, DomainEventKind::GuestJoinRequested).with_actor("p-9", None),
        );
        assert_eq!(participant_fallback.detail, "p-9 wants to join");

        let blank_display_name = draft_from_domain_event(
            &DomainEvent::new(2, DomainEventKind::GuestOffline)
                .with_actor("p-9", Some("   ".into())),
        );
        assert_eq!(blank_display_name.detail, "p-9 is offline");

        let no_actor =
            draft_from_domain_event(&DomainEvent::new(3, DomainEventKind::GuestJoinRequested));
        assert_eq!(no_actor.detail, "A guest wants to join");
        assert_eq!(no_actor.group_key, "join:unknown");

        let skip_without_track = draft_from_domain_event(&DomainEvent::new(
            4,
            DomainEventKind::SkipVoteOpened {
                playback_id: "playback-9".to_owned(),
                eligible_voters: 1,
            },
        ));
        assert!(skip_without_track.detail.contains("playback-9"));
    }

    #[test]
    fn categories_cover_all_event_kinds_and_serialize_as_snake_case() {
        use DomainEventKind::{
            GuestJoinApproved, GuestJoinRequested, GuestOffline, GuestQuit, GuestRemoved,
            SkipVoteOpened, SkipVotePassed, SkipVoteRejected, TrackLiked, TrackUnliked,
        };

        let presence = [
            GuestJoinRequested,
            GuestJoinApproved,
            GuestOffline,
            GuestQuit,
            GuestRemoved {
                reason: REMOVAL_REASON_HOST_REMOVED.to_owned(),
            },
        ];
        for kind in presence {
            assert_eq!(
                NotificationCategory::from_event_kind(&kind),
                NotificationCategory::GuestPresence
            );
            let event = DomainEvent::new(1, kind);
            assert_eq!(event.category(), NotificationCategory::GuestPresence);
        }
        let skip = [
            SkipVoteOpened {
                playback_id: "p".to_owned(),
                eligible_voters: 1,
            },
            SkipVotePassed {
                playback_id: "p".to_owned(),
                yes_votes: 1,
                no_votes: 0,
                eligible_voters: 1,
            },
            SkipVoteRejected {
                playback_id: "p".to_owned(),
                reason: SKIP_REJECTION_REASON_REJECTED.to_owned(),
            },
        ];
        for kind in skip {
            assert_eq!(
                NotificationCategory::from_event_kind(&kind),
                NotificationCategory::SkipVotes
            );
        }
        let likes = [
            TrackLiked {
                provider: "youtube".to_owned(),
                source_id: "v".to_owned(),
                like_count: 1,
            },
            TrackUnliked {
                provider: "youtube".to_owned(),
                source_id: "v".to_owned(),
                like_count: 0,
            },
        ];
        for kind in likes {
            assert_eq!(
                NotificationCategory::from_event_kind(&kind),
                NotificationCategory::Likes
            );
        }

        assert_eq!(
            serde_json::to_string(&NotificationCategory::GuestPresence).expect("serialize"),
            "\"guest_presence\""
        );
        assert_eq!(
            serde_json::to_string(&NotificationCategory::SkipVotes).expect("serialize"),
            "\"skip_votes\""
        );
        assert_eq!(
            serde_json::to_string(&NotificationCategory::Likes).expect("serialize"),
            "\"likes\""
        );
    }

    #[test]
    fn toast_policy_limits_toasts_to_actionable_events() {
        let preferences = NotificationPreferences::default();

        // Actionable join requests and guest-opened skip votes are toast-worthy.
        let join_request = actor_event(DomainEventKind::GuestJoinRequested);
        assert!(is_toast_worthy(&join_request));
        assert!(toast_eligible(&join_request, &preferences));

        let guest_skip_opened = actor_event(DomainEventKind::SkipVoteOpened {
            playback_id: "playback-1".to_owned(),
            eligible_voters: 3,
        });
        assert!(is_toast_worthy(&guest_skip_opened));
        assert!(toast_eligible(&guest_skip_opened, &preferences));

        // Host-opened/actor-less skip motions and self-opened host skip votes do not toast.
        let host_opened = DomainEvent::new(
            1,
            DomainEventKind::SkipVoteOpened {
                playback_id: "playback-1".to_owned(),
                eligible_voters: 3,
            },
        );
        assert!(!is_toast_worthy(&host_opened));
        let host_actor_opened = DomainEvent::new(
            1,
            DomainEventKind::SkipVoteOpened {
                playback_id: "playback-1".to_owned(),
                eligible_voters: 3,
            },
        )
        .with_actor("host", Some("Host".to_owned()));
        assert!(!is_toast_worthy(&host_actor_opened));

        // Routine presence, likes and vote results stay in durable history only.
        let quiet_kinds = [
            DomainEventKind::GuestJoinApproved,
            DomainEventKind::GuestOffline,
            DomainEventKind::GuestQuit,
            DomainEventKind::GuestRemoved {
                reason: REMOVAL_REASON_HOST_REMOVED.to_owned(),
            },
            DomainEventKind::SkipVotePassed {
                playback_id: "playback-1".to_owned(),
                yes_votes: 2,
                no_votes: 0,
                eligible_voters: 3,
            },
            DomainEventKind::SkipVoteRejected {
                playback_id: "playback-1".to_owned(),
                reason: SKIP_REJECTION_REASON_REJECTED.to_owned(),
            },
            DomainEventKind::TrackLiked {
                provider: "youtube".to_owned(),
                source_id: "vid-1".to_owned(),
                like_count: 1,
            },
            DomainEventKind::TrackUnliked {
                provider: "youtube".to_owned(),
                source_id: "vid-1".to_owned(),
                like_count: 0,
            },
        ];
        for kind in quiet_kinds {
            let event = actor_event(kind);
            assert!(!is_toast_worthy(&event), "unexpected toast for {event:?}");
            assert!(!toast_eligible(&event, &preferences));
        }

        // Preferences still gate eligible toasts while categories/history remain available.
        let mut muted = NotificationPreferences::default();
        muted.set_category(NotificationCategory::GuestPresence, false);
        assert!(muted.category_enabled(NotificationCategory::SkipVotes));
        assert!(!toast_eligible(&join_request, &muted));
        assert!(toast_eligible(&guest_skip_opened, &muted));
        muted.set_category(NotificationCategory::SkipVotes, false);
        assert!(!toast_eligible(&guest_skip_opened, &muted));
    }

    #[test]
    fn notification_preferences_default_enabled_and_tolerate_partial_settings() {
        let defaults = NotificationPreferences::default();
        assert!(!defaults.master_muted);
        assert!(defaults.guest_presence);
        assert!(defaults.skip_votes);
        assert!(defaults.likes);
        for category in [
            NotificationCategory::GuestPresence,
            NotificationCategory::SkipVotes,
            NotificationCategory::Likes,
        ] {
            assert!(defaults.category_enabled(category));
            assert!(defaults.allows_toast(category));
        }

        // Legacy/partial settings objects keep missing fields at their enabled defaults.
        let partial: NotificationPreferences =
            serde_json::from_str(r#"{"master_muted": true}"#).expect("deserialize partial");
        assert!(partial.master_muted);
        assert!(partial.guest_presence);
        assert!(partial.skip_votes);
        assert!(partial.likes);
        assert!(!partial.allows_toast(NotificationCategory::Likes));
        assert!(partial.category_enabled(NotificationCategory::Likes));

        let empty: NotificationPreferences = serde_json::from_str("{}").expect("deserialize empty");
        assert_eq!(empty, NotificationPreferences::default());

        let roundtrip: NotificationPreferences =
            serde_json::from_str(&serde_json::to_string(&partial).expect("serialize"))
                .expect("roundtrip");
        assert_eq!(roundtrip, partial);
    }

    #[test]
    fn category_toggles_and_master_mute_control_toasts() {
        let mut preferences = NotificationPreferences::default();
        preferences.set_category(NotificationCategory::SkipVotes, false);
        assert!(!preferences.category_enabled(NotificationCategory::SkipVotes));
        assert!(!preferences.allows_toast(NotificationCategory::SkipVotes));
        assert!(preferences.allows_toast(NotificationCategory::GuestPresence));
        assert!(preferences.category_enabled(NotificationCategory::Likes));

        preferences.set_category(NotificationCategory::SkipVotes, true);
        assert!(preferences.allows_toast(NotificationCategory::SkipVotes));

        preferences.master_muted = true;
        for category in [
            NotificationCategory::GuestPresence,
            NotificationCategory::SkipVotes,
            NotificationCategory::Likes,
        ] {
            assert!(preferences.category_enabled(category));
            assert!(!preferences.allows_toast(category));
        }
        preferences.master_muted = false;
        preferences.set_category(NotificationCategory::Likes, false);
        assert!(!preferences.allows_toast(NotificationCategory::Likes));
        assert!(preferences.allows_toast(NotificationCategory::GuestPresence));
    }

    #[test]
    fn queue_category_defaults_enabled_serializes_and_builds_drafts() {
        assert_eq!(
            serde_json::to_string(&NotificationCategory::Queue).expect("serialize"),
            "\"queue\""
        );
        let defaults = NotificationPreferences::default();
        assert!(defaults.queue);
        assert!(defaults.category_enabled(NotificationCategory::Queue));
        assert!(defaults.allows_toast(NotificationCategory::Queue));

        // Legacy settings without the queue field keep the enabled default.
        let legacy: NotificationPreferences =
            serde_json::from_str(r#"{"guest_presence":false,"skip_votes":false,"likes":false}"#)
                .expect("deserialize legacy preferences");
        assert!(legacy.queue);
        assert!(legacy.category_enabled(NotificationCategory::Queue));
        let mut muted = legacy;
        muted.master_muted = true;
        assert!(muted.category_enabled(NotificationCategory::Queue));
        assert!(!muted.allows_toast(NotificationCategory::Queue));
        muted.set_category(NotificationCategory::Queue, false);
        assert!(!muted.category_enabled(NotificationCategory::Queue));

        let filled =
            draft_queue_notification("queue-empty:7", Some(("Midnight City", Some("M83"))));
        assert_eq!(filled.category, NotificationCategory::Queue);
        assert_eq!(filled.group_key, "queue-empty:7");
        assert_eq!(filled.title, "Queue empty");
        assert_eq!(filled.detail, "Auto-filled Midnight City by M83");
        assert_eq!(filled.tone, "info");

        let no_artist = draft_queue_notification("queue-empty:8", Some(("Solo Track", None)));
        assert_eq!(no_artist.detail, "Auto-filled Solo Track");
        let no_track = draft_queue_notification("queue-empty:9", None);
        assert_eq!(
            no_track.detail,
            "No eligible track was found to auto-fill the queue."
        );
    }
}
