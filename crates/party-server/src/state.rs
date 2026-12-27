//! Shared server state.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use party_node::{PartyService, PartySnapshot};
use tokio::sync::{broadcast, watch};

use crate::lyrics::GuestLyricsProvider;
use crate::session::{InviteToken, SessionStore};
use crate::{
    GuestInviteView, GuestPlaybackView, GuestPresence,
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

/// Capacity of the playback broadcast channel.
pub(crate) const PLAYBACK_CHANNEL_CAPACITY: usize = 16;

/// Capacity of the invite (LAN/tunnel QR) broadcast channel.
pub(crate) const INVITE_CHANNEL_CAPACITY: usize = 8;

/// Capacity of the presence broadcast channel.
pub(crate) const PRESENCE_CHANNEL_CAPACITY: usize = 16;

/// Presence time-to-live: a guest seen within this window is considered online.
pub(crate) const PRESENCE_TTL: Duration = Duration::from_secs(20);

/// Visibility grace period: a disconnected guest stays listed as "seen recently" for this long
/// before disappearing from the room until they reconnect.
pub(crate) const PRESENCE_VISIBLE_TTL: Duration = Duration::from_secs(60);

/// Reserved stable participant identifier of the party host.
const HOST_PARTICIPANT_ID: &str = "host";

#[derive(Debug, Default)]
struct PresenceState {
    last_seen: HashMap<String, Instant>,
    ws_connections: HashMap<String, usize>,
    ws_disconnected_at: HashMap<String, Instant>,
}

/// Tracks lightweight per-participant presence for the guest server.
///
/// Activity (authenticated HTTP requests and WebSocket messages) updates `last_seen`; open
/// WebSocket connections are counted so that a participant stays online while connected. When
/// the last socket closes, the participant becomes offline but keeps a fresh `last_seen` so the
/// UI can show a grace-period "seen" status before the entry disappears.
#[derive(Clone, Debug)]
pub(crate) struct PresenceTracker {
    inner: Arc<Mutex<PresenceState>>,
    ttl: Duration,
    visible_ttl: Duration,
}

impl PresenceTracker {
    pub(crate) fn new() -> Self {
        Self::with_ttls(PRESENCE_TTL, PRESENCE_VISIBLE_TTL)
    }

    pub(crate) fn with_ttls(ttl: Duration, visible_ttl: Duration) -> Self {
        Self {
            inner: Arc::new(Mutex::new(PresenceState::default())),
            ttl,
            visible_ttl,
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
        guard.ws_disconnected_at.remove(participant);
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
        guard.ws_disconnected_at.remove(participant);
        guard
            .last_seen
            .insert(participant.to_owned(), Instant::now());
    }

    /// Unregisters one WebSocket connection and marks the participant offline when it was their
    /// last open socket, while keeping the disconnect time for the visibility grace period.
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
            let now = Instant::now();
            guard.ws_disconnected_at.insert(participant.to_owned(), now);
            guard.last_seen.insert(participant.to_owned(), now);
        }
    }

    /// Computes `(online, seconds_since_last_seen)` relative to `now`, or `None` when the guest
    /// should no longer be visible in the room (never seen, or offline past the grace period).
    pub(crate) fn status_at(&self, participant: &str, now: Instant) -> Option<(bool, Option<u64>)> {
        let guard = self.lock();
        let connected = guard
            .ws_connections
            .get(participant)
            .is_some_and(|count| *count > 0);
        let age = guard
            .last_seen
            .get(participant)
            .map(|seen| now.saturating_duration_since(*seen));
        let Some(age) = age else {
            return connected.then_some((true, None));
        };
        if !connected && age > self.visible_ttl {
            return None;
        }
        let disconnected = !connected && guard.ws_disconnected_at.contains_key(participant);
        let online = connected || (!disconnected && age <= self.ttl);
        Some((online, Some(age.as_secs())))
    }
}

/// Builds the public presence list for visible approved members of the current party snapshot.
///
/// Host entries are always reported online (`last_seen_secs = None`) so the Master can display
/// the host without the guest server tracking the host UI. Stale disconnected guests are omitted
/// until they reconnect. Entries are ordered online first, then by display name and participant
/// id.
pub(crate) fn collect_presence(
    party: &SharedParty,
    presence: &PresenceTracker,
) -> Vec<GuestPresence> {
    collect_presence_at(party, presence, Instant::now())
}

fn collect_presence_at(
    party: &SharedParty,
    presence: &PresenceTracker,
    now: Instant,
) -> Vec<GuestPresence> {
    let snapshot = match party.lock() {
        Ok(party) => party.snapshot(),
        Err(_) => return Vec::new(),
    };
    let mut entries: Vec<GuestPresence> = snapshot
        .members
        .into_iter()
        .filter_map(|member| {
            let participant = member.participant.as_str().to_owned();
            if member.is_host || participant == HOST_PARTICIPANT_ID {
                Some(GuestPresence {
                    participant,
                    display_name: member.display_name,
                    online: true,
                    last_seen_secs: None,
                })
            } else {
                let (online, last_seen_secs) = presence.status_at(&participant, now)?;
                Some(GuestPresence {
                    participant,
                    display_name: member.display_name,
                    online,
                    last_seen_secs,
                })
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
    pub(crate) playback_updates: broadcast::Sender<GuestPlaybackView>,
    pub(crate) invite_updates: broadcast::Sender<GuestInviteView>,
    pub(crate) presence_updates: broadcast::Sender<Vec<GuestPresence>>,
    pub(crate) last_presence: Arc<Mutex<Vec<GuestPresence>>>,
    pub(crate) presence: PresenceTracker,
    pub(crate) playback: Arc<Mutex<GuestPlaybackView>>,
    pub(crate) invite: Arc<Mutex<GuestInviteView>>,
    pub(crate) shutdown: watch::Sender<bool>,
    pub(crate) search: Option<Arc<dyn GuestSearchProvider>>,
    pub(crate) thumbnails: Option<Arc<dyn GuestThumbnailProvider>>,
    pub(crate) lyrics: Option<Arc<dyn GuestLyricsProvider>>,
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

    /// Returns the current invite view (LAN + optional tunnel QR codes).
    pub(crate) fn invite_view(&self) -> GuestInviteView {
        self.invite
            .lock()
            .map(|invite| invite.clone())
            .unwrap_or_else(|_| GuestInviteView {
                lan_invite_url: String::new(),
                public_invite_url: None,
                lan_qr_svg: String::new(),
                public_qr_svg: None,
            })
    }

    /// Recomputes the presence list and broadcasts it only when it changed.
    pub(crate) fn broadcast_presence(&self) {
        let entries = collect_presence(&self.party, &self.presence);
        let changed = match self.last_presence.lock() {
            Ok(mut last) => {
                if *last == entries {
                    false
                } else {
                    *last = entries.clone();
                    true
                }
            }
            Err(_) => false,
        };
        if changed {
            let _ = self.presence_updates.send(entries);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presence_tracks_touch_ws_expiry_and_visibility_grace() {
        let tracker = PresenceTracker::with_ttls(Duration::from_secs(20), Duration::from_secs(60));
        let start = Instant::now();

        assert_eq!(tracker.status_at("p-1", start), None);

        tracker.touch("p-1");
        let seen = tracker
            .lock()
            .last_seen
            .get("p-1")
            .copied()
            .expect("last seen recorded");
        assert_eq!(tracker.status_at("p-1", seen), Some((true, Some(0))));

        // Recent HTTP activity keeps the guest online.
        assert_eq!(
            tracker.status_at("p-1", seen + Duration::from_secs(10)),
            Some((true, Some(10)))
        );
        // Activity older than the online TTL is offline, but still visible during the grace period.
        assert_eq!(
            tracker.status_at("p-1", seen + Duration::from_secs(21)),
            Some((false, Some(21)))
        );
        // Past the visibility grace period the guest disappears from the room.
        assert_eq!(
            tracker.status_at("p-1", seen + Duration::from_secs(61)),
            None
        );

        // An open WebSocket keeps the participant online; disconnecting marks them offline while
        // keeping their disconnect time for the grace period.
        tracker.ws_connected("p-2");
        assert_eq!(
            tracker
                .status_at("p-2", Instant::now())
                .map(|status| status.0),
            Some(true)
        );
        tracker.ws_disconnected("p-2");
        let disconnected = tracker
            .lock()
            .last_seen
            .get("p-2")
            .copied()
            .expect("disconnect time recorded");
        assert_eq!(
            tracker.status_at("p-2", disconnected),
            Some((false, Some(0)))
        );
        assert_eq!(
            tracker.status_at("p-2", disconnected + Duration::from_secs(61)),
            None
        );

        // Multiple sockets keep the participant online until the last one closes.
        tracker.ws_connected("p-3");
        tracker.ws_connected("p-3");
        tracker.ws_disconnected("p-3");
        assert_eq!(
            tracker
                .status_at("p-3", Instant::now())
                .map(|status| status.0),
            Some(true)
        );
        tracker.ws_disconnected("p-3");
        assert_eq!(
            tracker
                .status_at("p-3", Instant::now())
                .map(|status| status.0),
            Some(false)
        );
    }

    #[test]
    fn empty_participant_ids_are_ignored() {
        let tracker = PresenceTracker::new();
        tracker.touch("");
        tracker.ws_connected("");
        tracker.ws_disconnected("");
        assert_eq!(tracker.status_at("", Instant::now()), None);
    }

    #[test]
    fn collect_presence_marks_host_online_orders_online_first_and_hides_stale_guests() {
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
        tracker.ws_connected(bob.as_str());
        tracker.ws_disconnected(bob.as_str());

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
            .expect("recently disconnected guest stays visible");
        assert!(!bob_entry.online);
        assert_eq!(bob_entry.last_seen_secs, Some(0));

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

        // Once past the visibility grace period, disconnected guests disappear entirely; the host
        // remains listed so the room is never empty.
        let future = Instant::now() + PRESENCE_VISIBLE_TTL + Duration::from_secs(5);
        let hidden = collect_presence_at(&party, &tracker, future);
        assert_eq!(hidden.len(), 1);
        assert_eq!(hidden[0].participant, "host");
        assert!(hidden[0].online);
    }
}
