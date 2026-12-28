//! Typed domain events and the synchronous in-process event bus.
//!
//! Domain events describe authoritative party transitions (joins, presence, removals, skip
//! votes and track likes). They are pure data types with enough context for the Master to build
//! a human-readable notification without reading another snapshot. [`EventBus`] dispatches
//! events synchronously after state mutations succeed, without holding its subscriber lock
//! while callbacks run.

use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

/// Removal reason recorded when the host kicked a participant.
pub const REMOVAL_REASON_HOST_REMOVED: &str = "host_removed";

/// Removal reason recorded when a participant's offline grace period expired.
pub const REMOVAL_REASON_OFFLINE_GRACE_EXPIRED: &str = "offline_grace_expired";

/// Rejection reason recorded when a skip vote could no longer pass.
pub const SKIP_REJECTION_REASON_REJECTED: &str = "rejected";

/// Rejection reason recorded when an open skip vote expired before resolution.
pub const SKIP_REJECTION_REASON_EXPIRED: &str = "expired";

/// Participant that triggered or is the subject of a domain event.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventActor {
    /// Party-scoped participant identifier.
    pub participant: String,
    /// Display name when known.
    pub display_name: Option<String>,
}

impl EventActor {
    /// Creates an event actor.
    #[must_use]
    pub fn new(participant: impl Into<String>, display_name: Option<String>) -> Self {
        Self {
            participant: participant.into(),
            display_name,
        }
    }
}

/// Track metadata attached to a domain event.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventTrack {
    /// Media provider key (`youtube`, `soundcloud`, `manual`, ...).
    pub provider: String,
    /// Provider-specific source identifier.
    pub source_id: String,
    /// Human-readable track title when known.
    pub title: Option<String>,
}

impl EventTrack {
    /// Creates track metadata.
    #[must_use]
    pub fn new(
        provider: impl Into<String>,
        source_id: impl Into<String>,
        title: Option<String>,
    ) -> Self {
        Self {
            provider: provider.into(),
            source_id: source_id.into(),
            title,
        }
    }
}

/// Typed payload of a domain event.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DomainEventKind {
    /// A guest asked to join the party (pending or immediately admitted).
    GuestJoinRequested,
    /// A guest became an approved party member.
    GuestJoinApproved,
    /// A guest transitioned to offline after a stable presence change.
    GuestOffline,
    /// A guest explicitly left the party.
    GuestQuit,
    /// A participant was removed from the party for the recorded reason.
    GuestRemoved {
        /// Removal reason, for example [`REMOVAL_REASON_HOST_REMOVED`].
        reason: String,
    },
    /// A skip vote opened for a playback.
    ///
    /// When a guest opens the motion through `request_skip`, [`DomainEvent::actor`] carries the
    /// requesting participant and display name so notifications and guest clients can say who
    /// wants to skip. Host-opened motions may have no actor.
    SkipVoteOpened {
        /// Playback identifier the motion is scoped to.
        playback_id: String,
        /// Number of participants eligible to vote.
        eligible_voters: u32,
    },
    /// A skip vote reached the strict-majority threshold and passed.
    SkipVotePassed {
        /// Playback identifier the motion is scoped to.
        playback_id: String,
        /// Yes votes recorded.
        yes_votes: u32,
        /// No votes recorded.
        no_votes: u32,
        /// Number of eligible voters.
        eligible_voters: u32,
    },
    /// A skip vote ended without passing (rejected or expired).
    SkipVoteRejected {
        /// Playback identifier the motion is scoped to.
        playback_id: String,
        /// Rejection reason, for example [`SKIP_REJECTION_REASON_REJECTED`].
        reason: String,
    },
    /// A participant liked a track.
    TrackLiked {
        /// Media provider key.
        provider: String,
        /// Provider-specific source identifier.
        source_id: String,
        /// Total likes on the track after the toggle.
        like_count: u32,
    },
    /// A participant removed their like from a track.
    TrackUnliked {
        /// Media provider key.
        provider: String,
        /// Provider-specific source identifier.
        source_id: String,
        /// Total likes on the track after the toggle.
        like_count: u32,
    },
}

/// A timestamped domain event with optional actor and track context.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomainEvent {
    /// Event identifier assigned by [`EventBus::publish`] (zero before publishing).
    pub id: u64,
    /// Unix timestamp in seconds when the event was created.
    pub timestamp_secs: u64,
    /// Participant that triggered or is the subject of the event, when applicable.
    pub actor: Option<EventActor>,
    /// Track metadata for track-related events, when available.
    pub track: Option<EventTrack>,
    /// Typed event payload.
    pub kind: DomainEventKind,
}

impl DomainEvent {
    /// Creates an unpublished domain event. The bus overwrites `id` on publish.
    #[must_use]
    pub fn new(timestamp_secs: u64, kind: DomainEventKind) -> Self {
        Self {
            id: 0,
            timestamp_secs,
            actor: None,
            track: None,
            kind,
        }
    }

    /// Attaches the actor context to this event.
    #[must_use]
    pub fn with_actor(
        mut self,
        participant: impl Into<String>,
        display_name: Option<String>,
    ) -> Self {
        self.actor = Some(EventActor::new(participant, display_name));
        self
    }

    /// Attaches track metadata to this event.
    #[must_use]
    pub fn with_track(
        mut self,
        provider: impl Into<String>,
        source_id: impl Into<String>,
        title: Option<String>,
    ) -> Self {
        self.track = Some(EventTrack::new(provider, source_id, title));
        self
    }
}

type Subscriber = Arc<dyn Fn(&DomainEvent) + Send + Sync + 'static>;

#[derive(Default)]
struct EventBusInner {
    next_event_id: AtomicU64,
    next_subscriber_id: AtomicU64,
    subscribers: Mutex<Vec<(u64, Subscriber)>>,
}

/// Cloneable synchronous in-process event bus.
///
/// Clones share the same subscriber list and event id counter. Publishing assigns a monotonically
/// increasing identifier starting at 1, copies the subscriber list under a short lock, releases
/// the lock, and then invokes each subscriber. A panicking subscriber is isolated with
/// [`catch_unwind`] so it cannot break other subscribers or the emitter.
#[derive(Clone, Default)]
pub struct EventBus {
    inner: Arc<EventBusInner>,
}

impl EventBus {
    /// Creates an empty event bus.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a subscriber and returns its monotonically increasing identifier starting at 1.
    pub fn subscribe<F>(&self, subscriber: F) -> u64
    where
        F: Fn(&DomainEvent) + Send + Sync + 'static,
    {
        let id = self.inner.next_subscriber_id.fetch_add(1, Ordering::SeqCst) + 1;
        let subscriber: Subscriber = Arc::new(subscriber);
        let mut subscribers = self
            .inner
            .subscribers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        subscribers.push((id, subscriber));
        id
    }

    /// Publishes an event, assigning its identifier and invoking all current subscribers.
    ///
    /// The subscriber list is snapshotted and the internal lock released before any callback
    /// runs, so subscribers may publish further events or mutate unrelated state without
    /// deadlocking the bus. Returns the event with its assigned identifier.
    pub fn publish(&self, mut event: DomainEvent) -> DomainEvent {
        let id = self.inner.next_event_id.fetch_add(1, Ordering::SeqCst) + 1;
        event.id = id;
        let subscribers: Vec<Subscriber> = {
            let subscribers = self
                .inner
                .subscribers
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            subscribers
                .iter()
                .map(|(_, subscriber)| Arc::clone(subscriber))
                .collect()
        };
        for subscriber in subscribers {
            let _ = catch_unwind(AssertUnwindSafe(|| subscriber(&event)));
        }
        event
    }

    /// Returns the number of registered subscribers.
    #[must_use]
    pub fn subscriber_count(&self) -> usize {
        self.inner
            .subscribers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }
}

impl fmt::Debug for EventBus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EventBus")
            .field("subscribers", &self.subscriber_count())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publish_assigns_monotonic_ids_and_returns_the_event() {
        let bus = EventBus::new();
        let mut first = DomainEvent::new(10, DomainEventKind::GuestJoinRequested);
        first.id = 99;
        let published = bus.publish(first);
        assert_eq!(published.id, 1);
        assert_eq!(published.timestamp_secs, 10);

        let second = bus.publish(DomainEvent::new(11, DomainEventKind::GuestJoinApproved));
        let third = bus.publish(DomainEvent::new(
            12,
            DomainEventKind::GuestRemoved {
                reason: REMOVAL_REASON_HOST_REMOVED.to_owned(),
            },
        ));
        assert_eq!(second.id, 2);
        assert_eq!(third.id, 3);
    }

    #[test]
    fn subscribers_receive_events_in_registration_order() {
        let bus = EventBus::new();
        let order = Arc::new(Mutex::new(Vec::new()));

        let first_order = Arc::clone(&order);
        let first_id = bus.subscribe(move |event| {
            first_order.lock().expect("lock").push(("first", event.id));
        });
        let second_order = Arc::clone(&order);
        let second_id = bus.subscribe(move |event| {
            second_order
                .lock()
                .expect("lock")
                .push(("second", event.id));
        });

        assert_eq!(first_id, 1);
        assert_eq!(second_id, 2);
        assert_eq!(bus.subscriber_count(), 2);

        let published = bus.publish(DomainEvent::new(20, DomainEventKind::GuestQuit));
        assert_eq!(published.id, 1);
        assert_eq!(
            *order.lock().expect("lock"),
            vec![("first", 1), ("second", 1)]
        );
    }

    #[test]
    fn panicking_subscriber_does_not_break_other_subscribers() {
        let bus = EventBus::new();
        let seen = Arc::new(Mutex::new(Vec::new()));

        bus.subscribe(|_| panic!("subscriber failure"));
        let seen_clone = Arc::clone(&seen);
        bus.subscribe(move |event| {
            seen_clone.lock().expect("lock").push(event.id);
        });

        let first = bus.publish(DomainEvent::new(1, DomainEventKind::GuestOffline));
        assert_eq!(first.id, 1);
        assert_eq!(*seen.lock().expect("lock"), vec![1]);

        let second = bus.publish(DomainEvent::new(2, DomainEventKind::GuestQuit));
        assert_eq!(second.id, 2);
        assert_eq!(*seen.lock().expect("lock"), vec![1, 2]);
    }

    #[test]
    fn subscribers_can_publish_reentrantly_and_subscribe_without_deadlock() {
        let bus = EventBus::new();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let nested_flag = Arc::new(AtomicU64::new(0));

        let publish_bus = bus.clone();
        let subscribe_bus = bus.clone();
        let seen_clone = Arc::clone(&seen);
        let nested_flag_clone = Arc::clone(&nested_flag);
        bus.subscribe(move |event| {
            seen_clone.lock().expect("lock").push(event.id);
            subscribe_bus.subscribe(|_| {});
            if event.kind == DomainEventKind::GuestJoinRequested
                && nested_flag_clone
                    .compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
            {
                let nested = publish_bus.publish(DomainEvent::new(9, DomainEventKind::GuestQuit));
                assert_eq!(nested.id, 2);
            }
        });

        let outer = bus.publish(DomainEvent::new(1, DomainEventKind::GuestJoinRequested));
        assert_eq!(outer.id, 1);
        assert_eq!(*seen.lock().expect("lock"), vec![1, 2]);
        // Each callback added a subscriber while dispatch was running.
        assert_eq!(bus.subscriber_count(), 3);

        // The bus remains usable after reentrant dispatch.
        let next = bus.publish(DomainEvent::new(3, DomainEventKind::GuestOffline));
        assert_eq!(next.id, 3);
    }

    #[test]
    fn debug_output_is_opaque_and_redacts_subscriber_state() {
        let bus = EventBus::new();
        let secret = "super-secret-invite-token";
        bus.subscribe(move |_| {
            let _ = secret;
        });
        let debug = format!("{bus:?}");
        assert!(debug.contains("EventBus"));
        assert!(debug.contains("subscribers: 1"));
        assert!(!debug.contains(secret));
    }

    #[test]
    fn event_kinds_serialize_with_snake_case_type_tags() {
        let event = DomainEvent::new(
            1_700_000_000,
            DomainEventKind::SkipVotePassed {
                playback_id: "playback-2".to_owned(),
                yes_votes: 2,
                no_votes: 1,
                eligible_voters: 3,
            },
        )
        .with_actor("p-1", Some("Alice".to_owned()))
        .with_track("youtube", "vid-1", Some("Song".to_owned()));
        let json = serde_json::to_value(&event).expect("serialize");
        assert_eq!(json["kind"]["type"], "skip_vote_passed");
        assert_eq!(json["kind"]["playback_id"], "playback-2");
        assert_eq!(json["kind"]["yes_votes"], 2);
        assert_eq!(json["actor"]["participant"], "p-1");
        assert_eq!(json["actor"]["display_name"], "Alice");
        assert_eq!(json["track"]["provider"], "youtube");
        assert_eq!(json["track"]["title"], "Song");

        let back: DomainEvent = serde_json::from_value(json).expect("deserialize");
        assert_eq!(back, event);

        let removed = serde_json::to_value(DomainEventKind::GuestRemoved {
            reason: REMOVAL_REASON_OFFLINE_GRACE_EXPIRED.to_owned(),
        })
        .expect("serialize");
        assert_eq!(
            removed,
            serde_json::json!({
                "type": "guest_removed",
                "reason": "offline_grace_expired",
            })
        );
    }
}
