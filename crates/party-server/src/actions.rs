//! Guest WebSocket message schema and guest-safe action handling.
//!
//! Only guest-safe operations are reachable from here: join the lobby, submit a manual or
//! YouTube proposal, cast a skip vote and request a refresh. Host and moderation operations
//! (approve, reject, host skip, policy or toolchain changes, ...) are deliberately absent from
//! both HTTP and WebSocket.

use std::sync::{Arc, MutexGuard};
use std::time::Instant;

use party_core::{JoinOutcome, SkipVoteChoice, VoteError};
use party_node::{MAX_PROPOSAL_TITLE_CHARS, PartyService, PartySnapshot, ServiceError};
use serde::{Deserialize, Serialize};

use crate::session::SessionId;
use crate::state::AppState;
use crate::{GuestInviteView, GuestPlaybackView, GuestPresence, GuestSyncView, GuestWaveformView};

/// Maximum accepted external media source identifier length (Unicode scalar values).
const MAX_SOURCE_ID_CHARS: usize = 256;

/// Outcome of handling one guest message.
#[derive(Debug)]
pub(crate) enum ActionOutcome {
    /// A guest action changed party state; the snapshot must be broadcast to every client.
    Broadcast(Box<PartySnapshot>),
    /// A guest action changed party state; also send a direct acknowledgement to the requester
    /// before broadcasting the snapshot.
    BroadcastWithAck {
        snapshot: Box<PartySnapshot>,
        ack: Box<ServerMessage>,
    },
    /// Reply with a snapshot to the requesting client only.
    Direct(Box<PartySnapshot>),
    /// Reply with an error message to the requesting client only.
    Error(String),
    /// End the requesting session and close its WebSocket with an application close frame.
    Close {
        snapshot: Option<Box<PartySnapshot>>,
        code: u16,
        reason: &'static str,
    },
}

/// Messages the server sends to guests.
#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum ServerMessage {
    Sync {
        protocol: u8,
        data: Box<GuestSyncView>,
    },
    Snapshot {
        data: Box<PartySnapshot>,
    },
    Playback {
        data: GuestPlaybackView,
    },
    Waveform {
        data: GuestWaveformView,
    },
    Presence {
        data: Vec<GuestPresence>,
    },
    Invite {
        data: GuestInviteView,
    },
    Error {
        message: String,
    },
    /// Direct join acknowledgement carrying the authoritative participant identity and role so
    /// the client never has to match its own display name in a broadcast snapshot.
    Joined {
        participant: String,
        display_name: String,
        pending: bool,
        role: String,
    },
}

/// Serializes a server message once so multiple sockets can share the encoded frame.
pub(crate) fn encode_server_message(message: &ServerMessage) -> Option<Arc<String>> {
    serde_json::to_string(message).ok().map(Arc::new)
}

#[derive(Debug, Deserialize)]
struct Envelope {
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Debug, Deserialize)]
struct JoinRequest {
    display_name: String,
}

#[derive(Debug, Deserialize)]
struct ProposalRequest {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    source_id: Option<String>,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    artist: Option<String>,
}

#[derive(Debug, Deserialize)]
struct VoteRequest {
    choice: String,
}

fn parse<T: for<'de> Deserialize<'de>>(text: &str) -> Result<T, ActionOutcome> {
    serde_json::from_str(text).map_err(|_| ActionOutcome::Error("invalid message".to_owned()))
}

fn lock_party(state: &AppState) -> Result<MutexGuard<'_, PartyService>, ActionOutcome> {
    state
        .party
        .lock()
        .map_err(|_| ActionOutcome::Error("party state is unavailable".to_owned()))
}

fn sync_reachability(state: &AppState) {
    if state.sync_party_reachability(Instant::now()) {
        state.broadcast_current_snapshot();
    }
}

/// Handles a single guest text message.
pub(crate) fn handle_guest_message(
    state: &AppState,
    session_id: &SessionId,
    text: &str,
) -> ActionOutcome {
    let envelope: Envelope = match parse(text) {
        Ok(envelope) => envelope,
        Err(outcome) => return outcome,
    };
    match envelope.kind.as_str() {
        "join" => handle_join(state, session_id, text),
        "submit_proposal" => handle_submit_proposal(state, session_id, text),
        "vote" => handle_vote(state, session_id, text),
        "request_skip" => handle_request_skip(state, session_id),
        "toggle_like" => handle_toggle_like(state, session_id),
        "leave_party" => handle_leave_party(state, session_id),
        "refresh" => match state.snapshot() {
            Ok(snapshot) => ActionOutcome::Direct(Box::new(snapshot)),
            Err(message) => ActionOutcome::Error(message.to_owned()),
        },
        _ => ActionOutcome::Error("unknown message type".to_owned()),
    }
}

fn handle_leave_party(state: &AppState, session_id: &SessionId) -> ActionOutcome {
    let Some(participant) = state.sessions.participant(&session_id.0) else {
        return ActionOutcome::Error("not joined".to_owned());
    };
    let mut party = match lock_party(state) {
        Ok(party) => party,
        Err(outcome) => return outcome,
    };
    let snapshot = party.snapshot();
    let member = snapshot
        .members
        .iter()
        .find(|member| member.participant == participant);
    if member.is_none() {
        let pending = snapshot
            .pending_joins
            .iter()
            .any(|request| request.participant == participant);
        let message = if pending {
            "join request is still pending approval (not an approved member yet)".to_owned()
        } else {
            format!("participant is not an approved member: {participant}")
        };
        return ActionOutcome::Error(message);
    }
    if participant.as_str() == "host" || member.is_some_and(|member| member.is_host) {
        return ActionOutcome::Error("the host cannot leave the party".to_owned());
    }
    match party.leave_participant(&participant) {
        Ok(()) => {
            let snapshot = party.snapshot();
            drop(party);
            // Keep the session cookie/participant mapping so the guest can rejoin with the same
            // identity at any time; only membership in the room and live connection are ended.
            state.presence.forget_participant(participant.as_str());
            state.forget_known_member(participant.as_str());
            state.connections.close_session(
                &session_id.0,
                crate::state::CLOSE_SESSION_ENDED,
                "left",
            );
            state.broadcast_presence();
            ActionOutcome::Close {
                snapshot: Some(Box::new(snapshot)),
                code: crate::state::CLOSE_SESSION_ENDED,
                reason: "left",
            }
        }
        Err(err) => ActionOutcome::Error(err.to_string()),
    }
}

fn handle_join(state: &AppState, session_id: &SessionId, text: &str) -> ActionOutcome {
    let request: JoinRequest = match parse(text) {
        Ok(request) => request,
        Err(outcome) => return outcome,
    };
    let existing = state.sessions.participant(&session_id.0);
    let mut party = match lock_party(state) {
        Ok(party) => party,
        Err(outcome) => return outcome,
    };
    if let Some(existing) = existing {
        let snapshot = party.snapshot();
        let still_in_party = snapshot
            .pending_joins
            .iter()
            .any(|pending| pending.participant == existing)
            || snapshot
                .members
                .iter()
                .any(|member| member.participant == existing);
        if still_in_party {
            // Idempotent join: retries and double-submits return the authoritative identity
            // instead of failing the guest.
            let pending = snapshot
                .pending_joins
                .iter()
                .any(|entry| entry.participant == existing);
            let display_name = snapshot
                .members
                .iter()
                .find(|member| member.participant == existing)
                .map(|member| member.display_name.clone())
                .or_else(|| {
                    snapshot
                        .pending_joins
                        .iter()
                        .find(|entry| entry.participant == existing)
                        .map(|entry| entry.display_name.clone())
                })
                .unwrap_or_else(|| request.display_name.trim().to_owned());
            let ack = ServerMessage::Joined {
                participant: existing.as_str().to_owned(),
                display_name,
                pending,
                role: if pending { "pending" } else { "member" }.to_owned(),
            };
            return ActionOutcome::BroadcastWithAck {
                snapshot: Box::new(snapshot),
                ack: Box::new(ack),
            };
        }
        // The participant was removed (offline grace, rejection or another transient absence):
        // preserve the session identity and re-register the same participant id under the
        // current join policy. Never clear the session mapping on a name conflict.
        match party.request_rejoin(existing, &request.display_name) {
            Ok(join) => {
                let snapshot = party.snapshot();
                drop(party);
                state
                    .sessions
                    .set_participant(&session_id.0, join.participant.clone());
                state.refresh_known_approved();
                let pending = join.outcome == JoinOutcome::Pending;
                let ack = ServerMessage::Joined {
                    participant: join.participant.as_str().to_owned(),
                    display_name: join.display_name,
                    pending,
                    role: if pending { "pending" } else { "member" }.to_owned(),
                };
                return ActionOutcome::BroadcastWithAck {
                    snapshot: Box::new(snapshot),
                    ack: Box::new(ack),
                };
            }
            Err(err) => return ActionOutcome::Error(err.to_string()),
        }
    }
    match party.request_join(&request.display_name) {
        Ok(join) => {
            let snapshot = party.snapshot();
            drop(party);
            state
                .sessions
                .set_participant(&session_id.0, join.participant.clone());
            state.refresh_known_approved();
            let pending = join.outcome == JoinOutcome::Pending;
            let ack = ServerMessage::Joined {
                participant: join.participant.as_str().to_owned(),
                display_name: join.display_name,
                pending,
                role: if pending { "pending" } else { "member" }.to_owned(),
            };
            ActionOutcome::BroadcastWithAck {
                snapshot: Box::new(snapshot),
                ack: Box::new(ack),
            }
        }
        Err(err) => ActionOutcome::Error(err.to_string()),
    }
}

fn handle_submit_proposal(state: &AppState, session_id: &SessionId, text: &str) -> ActionOutcome {
    let Some(participant) = state.sessions.participant(&session_id.0) else {
        return ActionOutcome::Error("not joined".to_owned());
    };
    let request: ProposalRequest = match parse(text) {
        Ok(request) => request,
        Err(outcome) => return outcome,
    };
    let Some(title) = request
        .title
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty())
    else {
        return ActionOutcome::Error("title is required".to_owned());
    };
    if title.chars().count() > MAX_PROPOSAL_TITLE_CHARS {
        return ActionOutcome::Error(format!(
            "proposal title must contain 1..={MAX_PROPOSAL_TITLE_CHARS} characters"
        ));
    }
    if title.chars().any(char::is_control) {
        return ActionOutcome::Error("invalid proposal title".to_owned());
    }
    let source_id = request.source_id.as_deref().map(str::trim).unwrap_or("");
    if source_id.is_empty() {
        return ActionOutcome::Error("source_id is required".to_owned());
    }
    if source_id.chars().count() > MAX_SOURCE_ID_CHARS || source_id.chars().any(char::is_control) {
        return ActionOutcome::Error("invalid source id".to_owned());
    }
    let requested_provider = request
        .provider
        .as_deref()
        .map(str::trim)
        .filter(|provider| !provider.is_empty());
    let provider = match requested_provider {
        Some(provider) => match provider.to_ascii_lowercase().as_str() {
            "youtube" => "youtube",
            "soundcloud" => "soundcloud",
            "local" => {
                // Guests may queue host local tracks only when the host search/collection
                // adapter confirms that the opaque source id is still available. Never trust
                // guest-supplied local/cached/origin flags.
                let available = state
                    .search
                    .as_ref()
                    .and_then(|search| search.track_badges("local", source_id))
                    .is_some();
                if !available {
                    return ActionOutcome::Error("local track is unavailable".to_owned());
                }
                "local"
            }
            _ => return ActionOutcome::Error("unsupported media provider".to_owned()),
        },
        None if source_id.bytes().all(|byte| byte.is_ascii_digit()) => "soundcloud",
        None => "youtube",
    };
    // Guest payloads may contribute a bounded artist fallback only; cached/local/origin claims
    // are never read from the guest message and are resolved from host metadata below.
    let artist = request.artist.as_deref().map(str::trim).filter(|artist| {
        !artist.is_empty() && artist.chars().count() <= 200 && !artist.chars().any(char::is_control)
    });
    let mut party = match lock_party(state) {
        Ok(party) => party,
        Err(outcome) => return outcome,
    };
    let result = party.submit_external_proposal_with_artist(
        &participant,
        title,
        provider,
        source_id,
        artist,
    );
    match result {
        Ok(_) => {
            drop(party);
            // Ask the host discovery/cache backend for authoritative cached/local badges and
            // store them on the party track metadata before broadcasting the snapshot.
            if let Some(search) = state.search.as_ref()
                && let Some(badges) = search.track_badges(provider, source_id)
                && let Ok(mut party) = state.party.lock()
            {
                party.set_track_availability(
                    provider,
                    source_id,
                    badges.cached,
                    badges.origin.as_deref(),
                );
            }
            let snapshot = match lock_party(state) {
                Ok(party) => party.snapshot(),
                Err(outcome) => return outcome,
            };
            ActionOutcome::Broadcast(Box::new(snapshot))
        }
        Err(err) => ActionOutcome::Error(err.to_string()),
    }
}

fn vote_error(err: ServiceError) -> ActionOutcome {
    match err {
        ServiceError::Vote(VoteError::AlreadyVoted(_)) => {
            ActionOutcome::Error("you already voted on this skip vote".to_owned())
        }
        other => ActionOutcome::Error(other.to_string()),
    }
}

fn handle_vote(state: &AppState, session_id: &SessionId, text: &str) -> ActionOutcome {
    let Some(participant) = state.sessions.participant(&session_id.0) else {
        return ActionOutcome::Error("not joined".to_owned());
    };
    let request: VoteRequest = match parse(text) {
        Ok(request) => request,
        Err(outcome) => return outcome,
    };
    let choice = match request.choice.trim().to_ascii_lowercase().as_str() {
        "yes" => SkipVoteChoice::Yes,
        "no" => SkipVoteChoice::No,
        _ => return ActionOutcome::Error("invalid vote choice".to_owned()),
    };
    sync_reachability(state);
    let mut party = match lock_party(state) {
        Ok(party) => party,
        Err(outcome) => return outcome,
    };
    match party.cast_vote(&participant, choice) {
        Ok(_) => {
            let snapshot = party.snapshot();
            drop(party);
            ActionOutcome::Broadcast(Box::new(snapshot))
        }
        Err(err) => vote_error(err),
    }
}

fn handle_toggle_like(state: &AppState, session_id: &SessionId) -> ActionOutcome {
    let Some(participant) = state.sessions.participant(&session_id.0) else {
        return ActionOutcome::Error("not joined".to_owned());
    };
    let mut party = match lock_party(state) {
        Ok(party) => party,
        Err(outcome) => return outcome,
    };
    let snapshot = party.snapshot();
    if !snapshot
        .members
        .iter()
        .any(|member| member.participant == participant)
    {
        let pending = snapshot
            .pending_joins
            .iter()
            .any(|request| request.participant == participant);
        let message = if pending {
            "join request is still pending approval (not an approved member yet)".to_owned()
        } else {
            format!("participant is not an approved member: {participant}")
        };
        return ActionOutcome::Error(message);
    }
    let Some(playback) = snapshot.current_playback.as_ref() else {
        return ActionOutcome::Error("no track is playing".to_owned());
    };
    let provider = playback.provider.clone();
    let source_id = playback.source_id.clone();
    match party.toggle_track_like(&participant, &provider, &source_id) {
        Ok(_) => {
            let snapshot = party.snapshot();
            drop(party);
            ActionOutcome::Broadcast(Box::new(snapshot))
        }
        Err(err) => ActionOutcome::Error(err.to_string()),
    }
}

fn handle_request_skip(state: &AppState, session_id: &SessionId) -> ActionOutcome {
    let Some(participant) = state.sessions.participant(&session_id.0) else {
        return ActionOutcome::Error("not joined".to_owned());
    };
    sync_reachability(state);
    let elapsed = match state.playback.lock() {
        Ok(playback) => playback.position_secs.unwrap_or(0.0),
        Err(_) => return ActionOutcome::Error("playback is unavailable".to_owned()),
    };
    let mut party = match lock_party(state) {
        Ok(party) => party,
        Err(outcome) => return outcome,
    };
    let snapshot = party.snapshot();
    if !snapshot
        .members
        .iter()
        .any(|member| member.participant == participant)
    {
        let pending = snapshot
            .pending_joins
            .iter()
            .any(|request| request.participant == participant);
        let message = if pending {
            "join request is still pending approval (not an approved member yet)".to_owned()
        } else {
            format!("participant is not an approved member: {participant}")
        };
        return ActionOutcome::Error(message);
    }
    if snapshot.current_playback.is_none() {
        return ActionOutcome::Error("no track is currently playing".to_owned());
    }
    match party.request_skip_vote(&participant, elapsed) {
        Ok(_) => {
            let snapshot = party.snapshot();
            drop(party);
            ActionOutcome::Broadcast(Box::new(snapshot))
        }
        Err(err) => vote_error(err),
    }
}
