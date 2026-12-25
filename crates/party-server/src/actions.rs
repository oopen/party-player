//! Guest WebSocket message schema and guest-safe action handling.
//!
//! Only guest-safe operations are reachable from here: join the lobby, submit a manual proposal,
//! cast a skip vote and request a refresh. Host and moderation operations (approve, reject, host
//! skip, policy or toolchain changes, ...) are deliberately absent from both HTTP and WebSocket.

use std::sync::MutexGuard;

use party_core::SkipVoteChoice;
use party_node::{PartyService, PartySnapshot};
use serde::{Deserialize, Serialize};

use crate::session::SessionId;
use crate::state::AppState;

/// Outcome of handling one guest message.
#[derive(Debug)]
pub(crate) enum ActionOutcome {
    /// A guest action changed party state; the snapshot must be broadcast to every client.
    Broadcast(Box<PartySnapshot>),
    /// Reply with a snapshot to the requesting client only.
    Direct(Box<PartySnapshot>),
    /// Reply with an error message to the requesting client only.
    Error(String),
}

/// Messages the server sends to guests.
#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum ServerMessage {
    Snapshot { data: Box<PartySnapshot> },
    Error { message: String },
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
    title: String,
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
        "refresh" => match state.snapshot() {
            Ok(snapshot) => ActionOutcome::Direct(Box::new(snapshot)),
            Err(message) => ActionOutcome::Error(message.to_owned()),
        },
        _ => ActionOutcome::Error("unknown message type".to_owned()),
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
            return ActionOutcome::Error("already joined".to_owned());
        }
        // The previous request was rejected or removed: allow this session to join again.
        state.sessions.clear_participant(&session_id.0);
    }
    match party.request_join(&request.display_name) {
        Ok(join) => {
            let snapshot = party.snapshot();
            drop(party);
            state
                .sessions
                .set_participant(&session_id.0, join.participant);
            ActionOutcome::Broadcast(Box::new(snapshot))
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
    let mut party = match lock_party(state) {
        Ok(party) => party,
        Err(outcome) => return outcome,
    };
    match party.submit_proposal(&participant, &request.title) {
        Ok(_) => {
            let snapshot = party.snapshot();
            drop(party);
            ActionOutcome::Broadcast(Box::new(snapshot))
        }
        Err(err) => ActionOutcome::Error(err.to_string()),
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
        Err(err) => ActionOutcome::Error(err.to_string()),
    }
}
