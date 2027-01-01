//! Shared server state, heartbeat-verified presence tracking and active connection registry.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use party_node::{PartyService, PartySnapshot};
use tokio::sync::{broadcast, mpsc, watch};

use crate::lyrics::GuestLyricsProvider;
use crate::session::SessionStore;
use crate::{
    GuestInviteView, GuestPlaybackView, GuestPresence, GuestRelayConfig, GuestRelayProvider,
    GuestServerTimings, GuestSyncView, GuestWaveformView,
    actions::{ServerMessage, encode_server_message},
    relay::SharedRelayConfig,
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

/// Capacity of the per-playback waveform broadcast channel.
pub(crate) const WAVEFORM_CHANNEL_CAPACITY: usize = 8;

/// Capacity of the invite (LAN/tunnel QR) broadcast channel.
pub(crate) const INVITE_CHANNEL_CAPACITY: usize = 8;

/// Capacity of the presence broadcast channel.
pub(crate) const PRESENCE_CHANNEL_CAPACITY: usize = 16;

/// Reserved stable participant identifier of the party host.
const HOST_PARTICIPANT_ID: &str = "host";

/// Application WebSocket close code for a deliberate party stop.
pub(crate) const CLOSE_PARTY_STOPPED: u16 = 4001;
/// Application WebSocket close code for revoked/removed/left sessions.
pub(crate) const CLOSE_SESSION_ENDED: u16 = 4003;
/// Application WebSocket close code for a connection that missed heartbeat Pongs.
pub(crate) const CLOSE_STALE_HEARTBEAT: u16 = 4004;

/// A close instruction delivered from the connection registry to one socket task.
#[derive(Clone, Debug)]
pub(crate) struct ConnectionClose {
    pub(crate) code: u16,
    pub(crate) reason: String,
}

#[derive(Debug)]
struct ConnectionEntry {
    session_id: String,
    close_tx: mpsc::UnboundedSender<ConnectionClose>,
}

#[derive(Debug, Default)]
struct ConnectionRegistryState {
    next_id: u64,
    connections: HashMap<u64, ConnectionEntry>,
}

/// Tracks active WebSocket connections so HTTP mutations can close them with explicit codes.
#[derive(Clone, Debug, Default)]
pub(crate) struct ConnectionRegistry {
    inner: Arc<Mutex<ConnectionRegistryState>>,
}

impl ConnectionRegistry {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, ConnectionRegistryState> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Registers one active connection for `session_id` and returns its id plus close receiver.
    pub(crate) fn register(
        &self,
        session_id: String,
    ) -> (u64, mpsc::UnboundedReceiver<ConnectionClose>) {
        let (close_tx, close_rx) = mpsc::unbounded_channel();
        let mut guard = self.lock();
        guard.next_id = guard.next_id.wrapping_add(1).max(1);
        let id = guard.next_id;
        guard.connections.insert(
            id,
            ConnectionEntry {
                session_id,
                close_tx,
            },
        );
        (id, close_rx)
    }

    pub(crate) fn unregister(&self, connection_id: u64) {
        self.lock().connections.remove(&connection_id);
    }

    pub(crate) fn close_session(&self, session_id: &str, code: u16, reason: &str) {
        let guard = self.lock();
        for entry in guard
            .connections
            .values()
            .filter(|entry| entry.session_id == session_id)
        {
            let _ = entry.close_tx.send(ConnectionClose {
                code,
                reason: reason.to_owned(),
            });
        }
    }

    pub(crate) fn close_all(&self, code: u16, reason: &str) {
        let guard = self.lock();
        for entry in guard.connections.values() {
            let _ = entry.close_tx.send(ConnectionClose {
                code,
                reason: reason.to_owned(),
            });
        }
    }

    pub(crate) fn active_count(&self) -> usize {
        self.lock().connections.len()
    }
}

#[derive(Debug)]
struct ConnectionRecord {
    participant: Option<String>,
    last_pong_at: Instant,
}

#[derive(Debug, Default)]
struct PresenceState {
    connections: HashMap<u64, ConnectionRecord>,
    participant_connections: HashMap<String, HashSet<u64>>,
    last_seen: HashMap<String, Instant>,
    disconnected_at: HashMap<String, Instant>,
    offline_pending: HashMap<String, Instant>,
}

/// Tracks heartbeat-verified WebSocket presence per connection and per participant.
///
/// Only native WebSocket Pong frames refresh `last_pong_at`; text/binary messages and HTTP
/// requests never grant online status. A participant is online only while at least one bound
/// connection is live (within the stale timeout). When the last connection ends, the participant
/// becomes visibly offline for the configured grace period; reconnect cancels pending offline
/// notifications and grace expiry.
#[derive(Clone, Debug)]
pub(crate) struct PresenceTracker {
    inner: Arc<Mutex<PresenceState>>,
    stale_timeout: Duration,
    offline_debounce: Duration,
    offline_grace: Duration,
}

impl PresenceTracker {
    #[cfg(test)]
    pub(crate) fn new() -> Self {
        Self::with_timings(&GuestServerTimings::default())
    }

    pub(crate) fn with_timings(timings: &GuestServerTimings) -> Self {
        Self {
            inner: Arc::new(Mutex::new(PresenceState::default())),
            stale_timeout: timings.stale_timeout,
            offline_debounce: timings.offline_debounce,
            offline_grace: timings.offline_grace,
        }
    }

    fn lock(&self) -> MutexGuard<'_, PresenceState> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn connection_live(&self, record: &ConnectionRecord, now: Instant) -> bool {
        now.saturating_duration_since(record.last_pong_at) <= self.stale_timeout
    }

    /// Registers a new authenticated WebSocket connection with its initial heartbeat timestamp.
    pub(crate) fn connect(&self, connection_id: u64, now: Instant) {
        let mut guard = self.lock();
        guard.connections.insert(
            connection_id,
            ConnectionRecord {
                participant: None,
                last_pong_at: now,
            },
        );
    }

    /// Records a native WebSocket Pong for one connection.
    pub(crate) fn pong(&self, connection_id: u64, now: Instant) -> bool {
        let mut guard = self.lock();
        let Some(record) = guard.connections.get_mut(&connection_id) else {
            return false;
        };
        record.last_pong_at = now;
        if let Some(participant) = record.participant.clone() {
            guard.last_seen.insert(participant, now);
        }
        true
    }

    /// Binds or unbinds a connection to a participant. Returns `true` when the binding changed.
    pub(crate) fn bind_participant(
        &self,
        connection_id: u64,
        participant: Option<&str>,
        now: Instant,
    ) -> bool {
        let current = participant
            .filter(|participant| !participant.is_empty())
            .map(str::to_owned);
        let mut guard = self.lock();
        let Some(previous) = guard
            .connections
            .get(&connection_id)
            .map(|record| record.participant.clone())
        else {
            return false;
        };
        if previous == current {
            return false;
        }
        if let Some(previous) = previous {
            let emptied = if let Some(set) = guard.participant_connections.get_mut(&previous) {
                set.remove(&connection_id);
                set.is_empty()
            } else {
                true
            };
            if emptied {
                guard.participant_connections.remove(&previous);
                guard.disconnected_at.insert(previous.clone(), now);
                guard.last_seen.insert(previous.clone(), now);
                guard
                    .offline_pending
                    .insert(previous, now + self.offline_debounce);
            }
        }
        if let Some(current) = current {
            if let Some(record) = guard.connections.get_mut(&connection_id) {
                record.participant = Some(current.clone());
            }
            guard
                .participant_connections
                .entry(current.clone())
                .or_default()
                .insert(connection_id);
            guard.disconnected_at.remove(&current);
            guard.offline_pending.remove(&current);
            guard.last_seen.insert(current, now);
        } else if let Some(record) = guard.connections.get_mut(&connection_id) {
            record.participant = None;
        }
        true
    }

    /// Unregisters one connection. Returns `true` when the participant's last connection ended.
    pub(crate) fn disconnect(&self, connection_id: u64, now: Instant) -> bool {
        let mut guard = self.lock();
        let Some(record) = guard.connections.remove(&connection_id) else {
            return false;
        };
        let Some(participant) = record.participant else {
            return false;
        };
        let emptied = if let Some(set) = guard.participant_connections.get_mut(&participant) {
            set.remove(&connection_id);
            set.is_empty()
        } else {
            true
        };
        if !emptied {
            return false;
        }
        guard.participant_connections.remove(&participant);
        guard.disconnected_at.insert(participant.clone(), now);
        guard.last_seen.insert(participant.clone(), now);
        guard
            .offline_pending
            .insert(participant, now + self.offline_debounce);
        true
    }

    /// Computes `(online, seconds_since_last_seen)` relative to `now`, or `None` when the guest
    /// should not be visible (never seen or offline past the grace period).
    pub(crate) fn status_at(&self, participant: &str, now: Instant) -> Option<(bool, Option<u64>)> {
        if participant.is_empty() {
            return None;
        }
        let guard = self.lock();
        let online = guard
            .participant_connections
            .get(participant)
            .is_some_and(|ids| {
                ids.iter().any(|id| {
                    guard
                        .connections
                        .get(id)
                        .is_some_and(|record| self.connection_live(record, now))
                })
            });
        if online {
            let age = guard
                .last_seen
                .get(participant)
                .map(|seen| now.saturating_duration_since(*seen).as_secs())
                .unwrap_or(0);
            return Some((true, Some(age)));
        }
        let last_seen = *guard.last_seen.get(participant)?;
        let disconnected_at = guard
            .disconnected_at
            .get(participant)
            .copied()
            .unwrap_or(last_seen);
        let age = now.saturating_duration_since(disconnected_at);
        if age >= self.offline_grace {
            return None;
        }
        Some((false, Some(age.as_secs())))
    }

    /// Returns participants with at least one live heartbeat-verified WebSocket connection.
    pub(crate) fn online_participants(&self, now: Instant) -> HashSet<String> {
        let guard = self.lock();
        guard
            .participant_connections
            .iter()
            .filter(|(_, ids)| {
                ids.iter().any(|id| {
                    guard
                        .connections
                        .get(id)
                        .is_some_and(|record| self.connection_live(record, now))
                })
            })
            .map(|(participant, _)| participant.clone())
            .collect()
    }

    /// Returns participants whose stable-offline notification debounce elapsed while still
    /// offline. Reconnecting before the debounce cancels the pending notification.
    pub(crate) fn take_due_offline_notifications(&self, now: Instant) -> Vec<String> {
        let mut guard = self.lock();
        let due: Vec<String> = guard
            .offline_pending
            .iter()
            .filter(|(_, due)| **due <= now)
            .map(|(participant, _)| participant.clone())
            .collect();
        let mut ready = Vec::new();
        for participant in due {
            guard.offline_pending.remove(&participant);
            if !guard.disconnected_at.contains_key(&participant) {
                continue;
            }
            let online = guard
                .participant_connections
                .get(&participant)
                .is_some_and(|ids| {
                    ids.iter().any(|id| {
                        guard
                            .connections
                            .get(id)
                            .is_some_and(|record| self.connection_live(record, now))
                    })
                });
            if !online {
                ready.push(participant);
            }
        }
        ready
    }

    /// Returns participants whose offline grace period expired. Their presence markers are
    /// cleared so removal only happens once.
    pub(crate) fn take_expired_offline(&self, now: Instant) -> Vec<String> {
        let mut guard = self.lock();
        let expired: Vec<String> = guard
            .disconnected_at
            .iter()
            .filter(|(participant, disconnected)| {
                let age = now.saturating_duration_since(**disconnected);
                if age < self.offline_grace {
                    return false;
                }
                !guard
                    .participant_connections
                    .get(*participant)
                    .is_some_and(|ids| {
                        ids.iter().any(|id| {
                            guard
                                .connections
                                .get(id)
                                .is_some_and(|record| self.connection_live(record, now))
                        })
                    })
            })
            .map(|(participant, _)| participant.clone())
            .collect();
        for participant in &expired {
            guard.disconnected_at.remove(participant);
            guard.offline_pending.remove(participant);
            guard.last_seen.remove(participant);
            if let Some(ids) = guard.participant_connections.remove(participant) {
                for id in ids {
                    if let Some(record) = guard.connections.get_mut(&id) {
                        record.participant = None;
                    }
                }
            }
        }
        expired
    }

    /// Forgets every presence marker for a participant that left or was removed.
    pub(crate) fn forget_participant(&self, participant: &str) {
        let mut guard = self.lock();
        if let Some(ids) = guard.participant_connections.remove(participant) {
            for id in ids {
                if let Some(record) = guard.connections.get_mut(&id) {
                    record.participant = None;
                }
            }
        }
        guard.disconnected_at.remove(participant);
        guard.offline_pending.remove(participant);
        guard.last_seen.remove(participant);
    }

    #[cfg(test)]
    pub(crate) fn connection_count(&self) -> usize {
        self.lock().connections.len()
    }
}

/// Builds the public presence list for visible approved members of the current party snapshot.
///
/// Host entries are always reported online (`last_seen_secs = None`) so the Master can display
/// the host without the guest server tracking the host UI. Stale disconnected guests are omitted
/// once their offline grace expires. Entries are ordered online first, then by display name and
/// participant id.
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
    pub(crate) updates: broadcast::Sender<Arc<String>>,
    pub(crate) playback_updates: broadcast::Sender<Arc<String>>,
    pub(crate) waveform_updates: broadcast::Sender<Arc<String>>,
    pub(crate) invite_updates: broadcast::Sender<Arc<String>>,
    pub(crate) presence_updates: broadcast::Sender<Arc<String>>,
    pub(crate) last_presence: Arc<Mutex<Vec<GuestPresence>>>,
    pub(crate) presence: PresenceTracker,
    pub(crate) playback: Arc<Mutex<GuestPlaybackView>>,
    pub(crate) waveform: Arc<Mutex<GuestWaveformView>>,
    pub(crate) invite: Arc<Mutex<GuestInviteView>>,
    pub(crate) relay_config: SharedRelayConfig,
    pub(crate) shutdown: watch::Sender<bool>,
    pub(crate) search: Option<Arc<dyn GuestSearchProvider>>,
    pub(crate) thumbnails: Option<Arc<dyn GuestThumbnailProvider>>,
    pub(crate) lyrics: Option<Arc<dyn GuestLyricsProvider>>,
    pub(crate) relay: Option<Arc<dyn GuestRelayProvider>>,
    pub(crate) search_gate: SearchGate,
    pub(crate) quality_gate: SearchGate,
    pub(crate) timings: GuestServerTimings,
    pub(crate) connections: ConnectionRegistry,
    pub(crate) known_approved: Arc<Mutex<HashSet<String>>>,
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

    /// Returns the current non-secret relay configuration.
    pub(crate) fn relay_config(&self) -> GuestRelayConfig {
        self.relay_config
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Returns the ready waveform for the current playback, if any.
    pub(crate) fn current_waveform(&self) -> Option<GuestWaveformView> {
        let current_id = self
            .playback
            .lock()
            .ok()
            .and_then(|playback| playback.playback_id.clone())?;
        let waveform = self.waveform.lock().ok()?.clone();
        (waveform.playback_id.as_deref() == Some(current_id.as_str()) && !waveform.peaks.is_empty())
            .then_some(waveform)
    }

    /// Builds the complete atomic initial/reconnect state.
    pub(crate) fn sync_view(&self) -> Result<GuestSyncView, &'static str> {
        let snapshot = self.snapshot()?;
        let playback = self
            .playback
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default();
        let waveform = self.current_waveform();
        let presence = collect_presence(&self.party, &self.presence);
        let invite = self.invite_view();
        let relay = self.relay_config();
        Ok(GuestSyncView {
            server_instance_id: self.sessions.server_instance_id(),
            snapshot,
            playback,
            waveform,
            presence,
            invite,
            relay,
        })
    }

    /// Pushes the current party snapshot to every connected WebSocket guest.
    pub(crate) fn broadcast_current_snapshot(&self) {
        let snapshot = match self.party.lock() {
            Ok(party) => party.snapshot(),
            Err(_) => return,
        };
        if let Some(encoded) = encode_server_message(&ServerMessage::Snapshot {
            data: Box::new(snapshot),
        }) {
            let _ = self.updates.send(encoded);
        }
    }

    /// Synchronizes the party service's reachable participant set with heartbeat-verified
    /// presence and re-evaluates any open skip motion.
    ///
    /// Returns `true` when an open skip motion changed so callers can broadcast a fresh snapshot.
    pub(crate) fn sync_party_reachability(&self, now: Instant) -> bool {
        let reachable: Vec<party_core::ParticipantId> = self
            .presence
            .online_participants(now)
            .into_iter()
            .map(party_core::ParticipantId::new)
            .collect();
        let mut party = match self.party.lock() {
            Ok(party) => party,
            Err(_) => return false,
        };
        party.set_reachable_participants(reachable)
    }

    /// Recomputes the presence list and broadcasts it only when visible presence changed.
    pub(crate) fn broadcast_presence(&self) {
        let entries = collect_presence(&self.party, &self.presence);
        let changed = match self.last_presence.lock() {
            Ok(mut last) => {
                if presence_signature(&last) == presence_signature(&entries) {
                    false
                } else {
                    *last = entries.clone();
                    true
                }
            }
            Err(_) => false,
        };
        if changed
            && let Some(encoded) = encode_server_message(&ServerMessage::Presence { data: entries })
        {
            let _ = self.presence_updates.send(encoded);
        }
    }

    /// Detects participants that were approved members before and disappeared from the party
    /// snapshot (host kick/removal), revoking their sessions and closing their sockets with
    /// `4003 removed`. Offline grace expiry forgets the participant in `known_approved` before
    /// removal, so it keeps the session/cookie mapping and is never mistaken for a host kick.
    pub(crate) fn reconcile_removed_participants(&self) {
        let snapshot = match self.party.lock() {
            Ok(party) => party.snapshot(),
            Err(_) => return,
        };
        let members: HashSet<String> = snapshot
            .members
            .iter()
            .map(|member| member.participant.as_str().to_owned())
            .collect();
        let pending: HashSet<String> = snapshot
            .pending_joins
            .iter()
            .map(|pending| pending.participant.as_str().to_owned())
            .collect();
        let removed: Vec<String> = {
            let mut known = self
                .known_approved
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let removed = known
                .iter()
                .filter(|participant| {
                    !members.contains(*participant) && !pending.contains(*participant)
                })
                .cloned()
                .collect();
            *known = members.iter().cloned().collect();
            removed
        };
        for participant in removed {
            self.presence.forget_participant(&participant);
            let session_ids = self.sessions.remove_sessions_for_participant(&participant);
            for session_id in session_ids {
                self.connections
                    .close_session(&session_id, CLOSE_SESSION_ENDED, "removed");
            }
        }
    }

    /// Clears the recorded approved-member set for a participant that left through an explicit
    /// action or grace expiry.
    pub(crate) fn forget_known_member(&self, participant: &str) {
        if let Ok(mut known) = self.known_approved.lock() {
            known.remove(participant);
        }
    }

    /// Refreshes the recorded approved-member set after a server-side join/admission mutation.
    pub(crate) fn refresh_known_approved(&self) {
        let snapshot = match self.party.lock() {
            Ok(party) => party.snapshot(),
            Err(_) => return,
        };
        let members: HashSet<String> = snapshot
            .members
            .iter()
            .map(|member| member.participant.as_str().to_owned())
            .collect();
        if let Ok(mut known) = self.known_approved.lock() {
            *known = members;
        }
    }
}

/// Semantic presence signature used to suppress redundant broadcasts while online guests'
/// activity ages tick or offline "seen" ages stay within the same coarse bucket.
fn presence_signature(entries: &[GuestPresence]) -> Vec<(String, String, bool, Option<u64>)> {
    entries
        .iter()
        .map(|entry| {
            (
                entry.participant.clone(),
                entry.display_name.clone(),
                entry.online,
                if entry.online {
                    None
                } else {
                    entry.last_seen_secs.map(|secs| secs / 10)
                },
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_timings() -> GuestServerTimings {
        GuestServerTimings {
            ping_interval: Duration::from_secs(15),
            stale_timeout: Duration::from_secs(45),
            offline_debounce: Duration::from_secs(30),
            offline_grace: Duration::from_secs(60),
            housekeeping_tick: Duration::from_secs(1),
        }
    }

    #[test]
    fn presence_signature_ignores_online_age_and_buckets_offline_age() {
        let online = GuestPresence {
            participant: "p-1".to_owned(),
            display_name: "Alice".to_owned(),
            online: true,
            last_seen_secs: Some(3),
        };
        let older_online = GuestPresence {
            last_seen_secs: Some(9),
            ..online.clone()
        };
        assert_eq!(
            presence_signature(std::slice::from_ref(&online)),
            presence_signature(std::slice::from_ref(&older_online))
        );
        let offline = GuestPresence {
            online: false,
            last_seen_secs: Some(12),
            ..online.clone()
        };
        let offline_same_bucket = GuestPresence {
            last_seen_secs: Some(19),
            ..offline.clone()
        };
        let offline_next_bucket = GuestPresence {
            last_seen_secs: Some(21),
            ..offline.clone()
        };
        assert_eq!(
            presence_signature(std::slice::from_ref(&offline)),
            presence_signature(std::slice::from_ref(&offline_same_bucket))
        );
        assert_ne!(
            presence_signature(std::slice::from_ref(&offline)),
            presence_signature(std::slice::from_ref(&offline_next_bucket))
        );
        assert_ne!(
            presence_signature(std::slice::from_ref(&online)),
            presence_signature(std::slice::from_ref(&offline))
        );
    }

    #[test]
    fn online_participants_requires_live_heartbeat_and_tracks_all_participants() {
        let tracker = PresenceTracker::with_timings(&test_timings());
        let start = Instant::now();
        tracker.connect(1, start);
        tracker.connect(2, start);
        tracker.bind_participant(1, Some("p-1"), start);
        tracker.bind_participant(2, Some("p-2"), start);
        assert_eq!(
            tracker.online_participants(start),
            HashSet::from(["p-1".to_owned(), "p-2".to_owned()])
        );
        // Keep p-2 alive while p-1 stops answering Pongs.
        assert!(tracker.pong(2, start + Duration::from_secs(20)));
        // Once p-1's connection is stale only p-2 remains live.
        let stale = start + Duration::from_secs(46);
        assert_eq!(
            tracker.online_participants(stale),
            HashSet::from(["p-2".to_owned()])
        );
        // A Pong restores liveness immediately.
        assert!(tracker.pong(1, stale));
        assert_eq!(
            tracker.online_participants(stale),
            HashSet::from(["p-1".to_owned(), "p-2".to_owned()])
        );
    }

    #[test]
    fn presence_requires_live_connection_and_only_pong_refreshes_liveness() {
        let tracker = PresenceTracker::with_timings(&test_timings());
        let start = Instant::now();

        assert_eq!(tracker.status_at("p-1", start), None);
        tracker.connect(1, start);
        assert!(tracker.bind_participant(1, Some("p-1"), start));
        assert_eq!(tracker.status_at("p-1", start), Some((true, Some(0))));

        // Liveness expires after the stale timeout unless a Pong refreshes last_pong_at.
        let stale = start + Duration::from_secs(46);
        assert_eq!(tracker.status_at("p-1", stale), Some((false, Some(46))));

        tracker.connect(2, start);
        tracker.bind_participant(2, Some("p-1"), start);
        assert!(tracker.pong(2, start + Duration::from_secs(20)));
        assert_eq!(
            tracker.status_at("p-1", start + Duration::from_secs(60)),
            Some((true, Some(40)))
        );
        // Without another pong the refreshed connection goes stale 46 s after its pong.
        assert_eq!(
            tracker
                .status_at("p-1", start + Duration::from_secs(67))
                .map(|status| status.0),
            Some(false)
        );
    }

    #[test]
    fn presence_multiple_connections_disconnect_and_grace() {
        let tracker = PresenceTracker::with_timings(&test_timings());
        let start = Instant::now();
        tracker.connect(1, start);
        tracker.connect(2, start);
        tracker.bind_participant(1, Some("p-1"), start);
        tracker.bind_participant(2, Some("p-1"), start);
        assert!(!tracker.disconnect(1, start));
        assert_eq!(
            tracker.status_at("p-1", start).map(|status| status.0),
            Some(true)
        );
        assert!(tracker.disconnect(2, start));
        assert_eq!(
            tracker
                .status_at("p-1", start + Duration::from_secs(10))
                .map(|status| status.0),
            Some(false)
        );
        // Reconnecting within grace restores online immediately and cancels pending timers.
        tracker.connect(3, start + Duration::from_secs(10));
        tracker.bind_participant(3, Some("p-1"), start + Duration::from_secs(10));
        assert_eq!(
            tracker
                .status_at("p-1", start + Duration::from_secs(10))
                .map(|status| status.0),
            Some(true)
        );
        assert!(
            tracker
                .take_expired_offline(start + Duration::from_secs(100))
                .is_empty()
        );

        // Disconnect again: visible offline until grace expires.
        assert!(tracker.disconnect(3, start + Duration::from_secs(20)));
        assert_eq!(
            tracker
                .status_at("p-1", start + Duration::from_secs(79))
                .map(|status| status.0),
            Some(false)
        );
        assert_eq!(
            tracker.status_at("p-1", start + Duration::from_secs(80)),
            None
        );
        assert_eq!(
            tracker.take_expired_offline(start + Duration::from_secs(80)),
            vec!["p-1".to_owned()]
        );
    }

    #[test]
    fn offline_debounce_fires_once_and_cancels_on_reconnect() {
        let tracker = PresenceTracker::with_timings(&test_timings());
        let start = Instant::now();
        tracker.connect(1, start);
        tracker.bind_participant(1, Some("p-1"), start);
        assert!(tracker.disconnect(1, start));
        assert!(
            tracker
                .take_due_offline_notifications(start + Duration::from_secs(29))
                .is_empty()
        );
        assert_eq!(
            tracker.take_due_offline_notifications(start + Duration::from_secs(30)),
            vec!["p-1".to_owned()]
        );
        // Only once per stable offline transition.
        assert!(
            tracker
                .take_due_offline_notifications(start + Duration::from_secs(31))
                .is_empty()
        );

        // Reconnect before debounce cancels the pending notification.
        tracker.connect(2, start + Duration::from_secs(40));
        tracker.bind_participant(2, Some("p-2"), start + Duration::from_secs(40));
        assert!(tracker.disconnect(2, start + Duration::from_secs(40)));
        tracker.connect(3, start + Duration::from_secs(50));
        tracker.bind_participant(3, Some("p-2"), start + Duration::from_secs(50));
        assert!(
            tracker
                .take_due_offline_notifications(start + Duration::from_secs(75))
                .is_empty()
        );
    }

    #[test]
    fn empty_participant_ids_are_ignored_and_forget_clears_state() {
        let tracker = PresenceTracker::new();
        let now = Instant::now();
        tracker.connect(1, now);
        assert!(!tracker.bind_participant(1, Some(""), now));
        assert_eq!(tracker.status_at("", now), None);
        assert!(!tracker.pong(99, now));
        tracker.forget_participant("missing");
        assert_eq!(tracker.connection_count(), 1);
    }

    #[test]
    fn collect_presence_marks_host_online_orders_online_first_and_hides_expired_guests() {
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

        let tracker = PresenceTracker::with_timings(&test_timings());
        let now = Instant::now();
        tracker.connect(1, now);
        tracker.bind_participant(1, Some(alice.as_str()), now);
        tracker.connect(2, now);
        tracker.bind_participant(2, Some(bob.as_str()), now);
        tracker.disconnect(2, now);

        let entries = collect_presence_at(&party, &tracker, now);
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

        // Once past the offline grace period, disconnected guests disappear entirely; the host
        // remains listed so the room is never empty.
        let future = now + Duration::from_secs(120);
        let hidden = collect_presence_at(&party, &tracker, future);
        assert_eq!(hidden.len(), 1);
        assert_eq!(hidden[0].participant, "host");
        assert!(hidden[0].online);
    }

    #[test]
    fn connection_registry_routes_close_commands_by_session_and_all() {
        let registry = ConnectionRegistry::new();
        let (first, mut first_rx) = registry.register("session-one".to_owned());
        let (second, mut second_rx) = registry.register("session-two".to_owned());
        registry.close_session("session-one", 4003, "removed");
        let close = first_rx.try_recv().expect("first close");
        assert_eq!(close.code, 4003);
        assert_eq!(close.reason, "removed");
        assert!(second_rx.try_recv().is_err());
        registry.close_all(4001, "party-stopped");
        let close = second_rx.try_recv().expect("second close");
        assert_eq!(close.code, 4001);
        registry.unregister(first);
        registry.unregister(second);
        assert_eq!(registry.active_count(), 0);
    }
}
