//! Shared server state.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use party_node::{PartyService, PartySnapshot};
use tokio::sync::{broadcast, watch};

use crate::session::{InviteToken, SessionStore};
use crate::{
    GuestPlaybackView, GuestPresence,
    search::{GuestSearchProvider, GuestThumbnailProvider, SearchGate},
};

/// Shared handle to the party service, owned by the Master app and read/written by the guest
/// server.
///
/// This is a `std::sync::Mutex`: every lock is held only for a short synchronous service call
/// and never across an `.await` point.
pub type SharedParty = Arc<Mutex<PartyService>>;

/// Capacity of the snapshot broadcast channel. Slow WebSocket clients that lag behind receive a
/// fresh snapshot instead of an event backlog.
pub(crate) const SNAPSHOT_CHANNEL_CAPACITY: usize = 64;

/// Capacity of the lightweight ping broadcast channel.
pub(crate) const PING_CHANNEL_CAPACITY: usize = 16;

/// Presence time-to-live: a guest seen within this window is considered online.
pub(crate) const PRESENCE_TTL: Duration = Duration::from_secs(20);

/// Reserved stable participant identifier of the party host.
const HOST_PARTICIPANT_ID: &str = "host";

/// A lightweight ping forwarded to one guest WebSocket connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PingEvent {
    pub(crate) participant: String,
    pub(crate) from: Option<String>,
    pub(crate) message: String,
}

#[derive(Debug, Default)]
struct PresenceState {
    last_seen: HashMap<String, Instant>,
    ws_connections: HashMap<String, usize>,
}

/// Tracks lightweight per-participant presence for the guest server.
///
/// Activity (authenticated HTTP requests and WebSocket messages) updates `last_seen`; open
/// WebSocket connections are counted so that a participant stays online while connected and is
/// marked offline immediately when their last socket disconnects (until the next HTTP request).
#[derive(Clone, Debug)]
pub(crate) struct PresenceTracker {
    inner: Arc<Mutex<PresenceState>>,
    ttl: Duration,
}

impl PresenceTracker {
    pub(crate) fn new() -> Self {
        Self::with_ttl(PRESENCE_TTL)
    }

    pub(crate) fn with_ttl(ttl: Duration) -> Self {
        Self {
            inner: Arc::new(Mutex::new(PresenceState::default())),
            ttl,
        }
    }

    fn lock(&self) -> MutexGuard<'_, PresenceState> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Records authenticated activity for `participant`.
    pub(crate) fn touch(&self, participant: &str) {
        if participant.is_empty() {
            return;
        }
        let mut guard = self.lock();
        guard
            .last_seen
            .insert(participant.to_owned(), Instant::now());
    }

    /// Registers one open WebSocket connection for `participant`.
    pub(crate) fn ws_connected(&self, participant: &str) {
        if participant.is_empty() {
            return;
        }
        let mut guard = self.lock();
        *guard
            .ws_connections
            .entry(participant.to_owned())
            .or_insert(0) += 1;
        guard
            .last_seen
            .insert(participant.to_owned(), Instant::now());
    }

    /// Unregisters one WebSocket connection and marks the participant offline when it was their
    /// last open socket.
    pub(crate) fn ws_disconnected(&self, participant: &str) {
        if participant.is_empty() {
            return;
        }
        let mut guard = self.lock();
        let mut remove = false;
        if let Some(count) = guard.ws_connections.get_mut(participant) {
            *count = count.saturating_sub(1);
            remove = *count == 0;
        }
        if remove {
            guard.ws_connections.remove(participant);
            guard.last_seen.remove(participant);
        }
    }

    /// Returns `true` when at least one WebSocket is currently registered for `participant`.
    pub(crate) fn has_ws_connection(&self, participant: &str) -> bool {
        self.lock()
            .ws_connections
            .get(participant)
            .is_some_and(|count| *count > 0)
    }

    /// Computes `(online, seconds_since_last_seen)` relative to `now`.
    pub(crate) fn status_at(&self, participant: &str, now: Instant) -> (bool, Option<u64>) {
        let guard = self.lock();
        let connected = guard
            .ws_connections
            .get(participant)
            .is_some_and(|count| *count > 0);
        let age = guard
            .last_seen
            .get(participant)
            .map(|seen| now.saturating_duration_since(*seen));
        let fresh = age.is_some_and(|age| age <= self.ttl);
        (connected || fresh, age.map(|age| age.as_secs()))
    }
}

/// Builds the public presence list for all approved members of the current party snapshot.
///
/// Host entries are always reported online (`last_seen_secs = None`) so the Master can display
/// the host without the guest server tracking the host UI. Guests are ordered online first, then
/// by display name and participant id.
pub(crate) fn collect_presence(
    party: &SharedParty,
    presence: &PresenceTracker,
) -> Vec<GuestPresence> {
    let snapshot = match party.lock() {
        Ok(party) => party.snapshot(),
        Err(_) => return Vec::new(),
    };
    let now = Instant::now();
    let mut entries: Vec<GuestPresence> = snapshot
        .members
        .into_iter()
        .map(|member| {
            let participant = member.participant.as_str().to_owned();
            if member.is_host || participant == HOST_PARTICIPANT_ID {
                GuestPresence {
                    participant,
                    display_name: member.display_name,
                    online: true,
                    last_seen_secs: None,
                }
            } else {
                let (online, last_seen_secs) = presence.status_at(&participant, now);
                GuestPresence {
                    participant,
                    display_name: member.display_name,
                    online,
                    last_seen_secs,
                }
            }
        })
        .collect();
    entries.sort_by(|left, right| {
        right
            .online
            .cmp(&left.online)
            .then_with(|| {
                left.display_name
                    .to_lowercase()
                    .cmp(&right.display_name.to_lowercase())
            })
            .then_with(|| left.participant.cmp(&right.participant))
    });
    entries
}

/// State shared by every HTTP and WebSocket handler.
#[derive(Clone)]
pub(crate) struct AppState {
    pub(crate) party: SharedParty,
    pub(crate) sessions: SessionStore,
    pub(crate) invite_token: InviteToken,
    pub(crate) qr_svg: Arc<str>,
    pub(crate) updates: broadcast::Sender<PartySnapshot>,
    pub(crate) pings: broadcast::Sender<PingEvent>,
    pub(crate) presence: PresenceTracker,
    pub(crate) playback: Arc<Mutex<GuestPlaybackView>>,
    pub(crate) shutdown: watch::Sender<bool>,
    pub(crate) search: Option<Arc<dyn GuestSearchProvider>>,
    pub(crate) thumbnails: Option<Arc<dyn GuestThumbnailProvider>>,
    pub(crate) search_gate: SearchGate,
}

impl AppState {
    /// Takes a snapshot of the party, or returns a safe error message when the party lock is
    /// poisoned.
    pub(crate) fn snapshot(&self) -> Result<PartySnapshot, &'static str> {
        let party = self
            .party
            .lock()
            .map_err(|_| "party state is unavailable")?;
        Ok(party.snapshot())
    }

    /// Returns the party display name for public metadata such as mDNS.
    pub(crate) fn party_name(&self) -> String {
        self.party.lock().map_or_else(
            |_| "Party".to_owned(),
            |party| party.party_name().to_owned(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presence_tracks_touch_ws_and_expiry() {
        let tracker = PresenceTracker::with_ttl(Duration::from_secs(20));
        let start = Instant::now();

        assert_eq!(tracker.status_at("p-1", start), (false, None));

        tracker.touch("p-1");
        let now = Instant::now();
        let (online, age) = tracker.status_at("p-1", now);
        assert!(online);
        assert_eq!(age, Some(0));

        // Activity older than the TTL is offline, but still reports its age.
        let seen = tracker
            .lock()
            .last_seen
            .get("p-1")
            .copied()
            .expect("last seen recorded");
        assert_eq!(
            tracker.status_at("p-1", seen + Duration::from_secs(21)),
            (false, Some(21))
        );

        // An open WebSocket keeps the participant online and disconnecting marks them offline.
        tracker.ws_connected("p-2");
        assert!(tracker.has_ws_connection("p-2"));
        assert!(tracker.status_at("p-2", Instant::now()).0);
        tracker.ws_disconnected("p-2");
        assert!(!tracker.has_ws_connection("p-2"));
        assert_eq!(tracker.status_at("p-2", Instant::now()), (false, None));

        // Multiple sockets keep the participant online until the last one closes.
        tracker.ws_connected("p-3");
        tracker.ws_connected("p-3");
        tracker.ws_disconnected("p-3");
        assert!(tracker.has_ws_connection("p-3"));
        assert!(tracker.status_at("p-3", Instant::now()).0);
        tracker.ws_disconnected("p-3");
        assert!(!tracker.status_at("p-3", Instant::now()).0);
    }

    #[test]
    fn empty_participant_ids_are_ignored() {
        let tracker = PresenceTracker::new();
        tracker.touch("");
        tracker.ws_connected("");
        tracker.ws_disconnected("");
        assert!(!tracker.has_ws_connection(""));
        assert_eq!(tracker.status_at("", Instant::now()), (false, None));
    }

    #[test]
    fn collect_presence_marks_host_online_and_orders_online_first() {
        let party = Arc::new(Mutex::new(PartyService::new_with_policy(
            "Test Party",
            party_core::JoinPolicy::ApprovalRequired,
        )));
        let alice = {
            let join = party
                .lock()
                .expect("party")
                .request_join("Alice")
                .expect("join");
            party
                .lock()
                .expect("party")
                .approve_join(&join.participant)
                .expect("approve");
            join.participant
        };
        let bob = {
            let join = party
                .lock()
                .expect("party")
                .request_join("Bob")
                .expect("join");
            party
                .lock()
                .expect("party")
                .approve_join(&join.participant)
                .expect("approve");
            join.participant
        };
        party
            .lock()
            .expect("party")
            .ensure_host_member("DJ Host")
            .expect("host");

        let tracker = PresenceTracker::new();
        tracker.touch(alice.as_str());

        let entries = collect_presence(&party, &tracker);
        assert_eq!(entries.len(), 3);
        let host_entry = entries
            .iter()
            .find(|entry| entry.participant == "host")
            .expect("host presence");
        assert!(host_entry.online);
        assert_eq!(host_entry.last_seen_secs, None);
        assert_eq!(host_entry.display_name, "DJ Host");

        let alice_entry = entries
            .iter()
            .find(|entry| entry.participant == alice.as_str())
            .expect("alice presence");
        assert!(alice_entry.online);
        assert_eq!(alice_entry.last_seen_secs, Some(0));

        let bob_entry = entries
            .iter()
            .find(|entry| entry.participant == bob.as_str())
            .expect("bob presence");
        assert!(!bob_entry.online);
        assert_eq!(bob_entry.last_seen_secs, None);
        // Online entries are sorted before offline entries, then by display name.
        let first_offline = entries
            .iter()
            .position(|entry| !entry.online)
            .expect("offline entry");
        assert!(entries[..first_offline].iter().all(|entry| entry.online));
        assert!(entries[first_offline..].iter().all(|entry| !entry.online));
        let online_names: Vec<&str> = entries[..first_offline]
            .iter()
            .map(|entry| entry.display_name.as_str())
            .collect();
        let mut sorted_names = online_names.clone();
        sorted_names.sort_by_key(|name| name.to_lowercase());
        assert_eq!(online_names, sorted_names);
    }
}
