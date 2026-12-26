//! Shared server state.

use std::sync::{Arc, Mutex};

use party_node::{PartyService, PartySnapshot};
use tokio::sync::{broadcast, watch};

use crate::session::{InviteToken, SessionStore};
use crate::{
    GuestPlaybackView,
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

/// State shared by every HTTP and WebSocket handler.
#[derive(Clone)]
pub(crate) struct AppState {
    pub(crate) party: SharedParty,
    pub(crate) sessions: SessionStore,
    pub(crate) invite_token: InviteToken,
    pub(crate) updates: broadcast::Sender<PartySnapshot>,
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
