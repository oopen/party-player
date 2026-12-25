//! Tauri shell for the Party Player Master console (Linux arm64 first).
//!
//! Commands are thin wrappers around `party-node::PartyService` and `party-toolchain`; domain
//! rules stay in Rust crates so the future guest web server can reuse the same service.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use party_core::{JoinPolicy, ParticipantId, SkipVoteChoice};
use party_media::{InnertubeProvider, SearchRequest};
use party_node::{PartyService, PartySnapshot, ServiceError};
use party_toolchain::{ToolchainState, current_target};
use serde::Serialize;
use tauri::{Manager, State};

struct AppState {
    party: Mutex<PartyService>,
    innertube: Arc<Mutex<Option<InnertubeProvider>>>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SearchResultDto {
    provider: String,
    source_id: String,
    title: String,
    author: Option<String>,
    duration_secs: Option<u64>,
    url: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AppInfoDto {
    name: String,
    version: String,
    target: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ToolchainStatusDto {
    root: String,
    updates_frozen: bool,
    components: Vec<ToolchainComponentDto>,
    error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ToolchainComponentDto {
    id: String,
    active_version: String,
    target: String,
    dir: String,
    previous_version: Option<String>,
    binaries: Vec<String>,
}

fn with_party(
    state: &State<'_, AppState>,
    action: impl FnOnce(&mut PartyService) -> Result<(), ServiceError>,
) -> Result<PartySnapshot, String> {
    let mut party = state
        .party
        .lock()
        .map_err(|_| "party state lock is poisoned".to_owned())?;
    action(&mut party).map_err(|error| error.to_string())?;
    Ok(party.snapshot())
}

#[tauri::command]
fn get_snapshot(state: State<'_, AppState>) -> Result<PartySnapshot, String> {
    let party = state
        .party
        .lock()
        .map_err(|_| "party state lock is poisoned".to_owned())?;
    Ok(party.snapshot())
}

#[tauri::command]
fn request_join(state: State<'_, AppState>, display_name: String) -> Result<PartySnapshot, String> {
    with_party(&state, |party| {
        party.request_join(display_name)?;
        Ok(())
    })
}

#[tauri::command]
fn approve_join(state: State<'_, AppState>, participant: String) -> Result<PartySnapshot, String> {
    with_party(&state, |party| {
        party.approve_join(&ParticipantId::new(participant))?;
        Ok(())
    })
}

#[tauri::command]
fn reject_join(state: State<'_, AppState>, participant: String) -> Result<PartySnapshot, String> {
    with_party(&state, |party| {
        party.reject_join(&ParticipantId::new(participant))?;
        Ok(())
    })
}

#[tauri::command]
fn set_join_policy(state: State<'_, AppState>, policy: JoinPolicy) -> Result<PartySnapshot, String> {
    with_party(&state, |party| {
        party.set_join_policy(policy);
        Ok(())
    })
}

#[tauri::command]
fn submit_proposal(
    state: State<'_, AppState>,
    participant: String,
    title: String,
) -> Result<PartySnapshot, String> {
    with_party(&state, |party| {
        party.submit_proposal(&ParticipantId::new(participant), title)?;
        Ok(())
    })
}

#[tauri::command]
fn start_next_round(state: State<'_, AppState>) -> Result<PartySnapshot, String> {
    with_party(&state, |party| {
        party.start_next_round()?;
        Ok(())
    })
}

#[tauri::command]
fn next_turn(state: State<'_, AppState>) -> Result<PartySnapshot, String> {
    with_party(&state, |party| {
        party.next_turn()?;
        Ok(())
    })
}

#[tauri::command]
fn open_skip_motion(state: State<'_, AppState>, elapsed_secs: f64) -> Result<PartySnapshot, String> {
    with_party(&state, |party| {
        party.open_skip_motion(elapsed_secs)?;
        Ok(())
    })
}

#[tauri::command]
fn cast_vote(
    state: State<'_, AppState>,
    voter: String,
    choice: SkipVoteChoice,
) -> Result<PartySnapshot, String> {
    with_party(&state, |party| {
        party.cast_vote(&ParticipantId::new(voter), choice)?;
        Ok(())
    })
}

#[tauri::command]
fn host_skip_current(state: State<'_, AppState>) -> Result<PartySnapshot, String> {
    with_party(&state, |party| {
        party.host_skip_current()?;
        Ok(())
    })
}

fn toolchain_root(app: &tauri::AppHandle) -> PathBuf {
    if let Some(dir) = std::env::var_os("PARTY_PLAYER_TOOLCHAIN_DIR") {
        return PathBuf::from(dir);
    }
    app.path()
        .app_data_dir()
        .map(|dir| dir.join("toolchain"))
        .unwrap_or_else(|_| PathBuf::from(".party-player/toolchain"))
}

#[tauri::command]
fn get_toolchain_status(app: tauri::AppHandle) -> ToolchainStatusDto {
    let root = toolchain_root(&app);
    match ToolchainState::load(&root) {
        Ok(state) => {
            let components = state
                .components
                .iter()
                .map(|(id, component)| ToolchainComponentDto {
                    id: id.clone(),
                    active_version: component.active.version.clone(),
                    target: component.active.target.clone(),
                    dir: component.active.dir.clone(),
                    previous_version: component
                        .previous
                        .as_ref()
                        .map(|previous| previous.version.clone()),
                    binaries: component.active.binaries.keys().cloned().collect(),
                })
                .collect();
            ToolchainStatusDto {
                root: root.display().to_string(),
                updates_frozen: state.updates_frozen,
                components,
                error: None,
            }
        }
        Err(error) => ToolchainStatusDto {
            root: root.display().to_string(),
            updates_frozen: false,
            components: Vec::new(),
            error: Some(error.to_string()),
        },
    }
}

#[tauri::command]
fn get_app_info() -> AppInfoDto {
    AppInfoDto {
        name: "Party Player".to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        target: current_target().to_owned(),
    }
}

/// Searches YouTube through the in-process `innertube-rs` client (no external binary).
///
/// The provider is initialized lazily on first use; initialization and the search run on a
/// blocking worker thread so the UI and Tauri runtime stay responsive.
#[tauri::command]
async fn search_youtube(
    state: State<'_, AppState>,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<SearchResultDto>, String> {
    let slot = Arc::clone(&state.innertube);
    let limit = limit.unwrap_or(8).clamp(1, 20);
    tauri::async_runtime::spawn_blocking(move || {
        let mut guard = slot
            .lock()
            .map_err(|_| "innertube provider lock is poisoned".to_owned())?;
        if guard.is_none() {
            *guard = Some(InnertubeProvider::new().map_err(|error| error.to_string())?);
        }
        let provider = guard
            .as_ref()
            .ok_or_else(|| "innertube provider is unavailable".to_owned())?;
        let results = provider
            .search_videos(SearchRequest::new(query, limit))
            .map_err(|error| error.to_string())?;
        Ok(results
            .into_iter()
            .map(|result| SearchResultDto {
                provider: result.provider,
                source_id: result.source_id,
                title: result.title,
                author: result.author,
                duration_secs: result.duration_secs,
                url: result.url,
            })
            .collect())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default()
        .manage(AppState {
            party: Mutex::new(PartyService::new("Friday Night Party")),
            innertube: Arc::new(Mutex::new(None)),
        })
        .invoke_handler(tauri::generate_handler![
            get_snapshot,
            request_join,
            approve_join,
            reject_join,
            set_join_policy,
            submit_proposal,
            start_next_round,
            next_turn,
            open_skip_motion,
            cast_vote,
            host_skip_current,
            get_toolchain_status,
            get_app_info,
            search_youtube,
        ]);

    if let Err(error) = builder.run(tauri::generate_context!()) {
        eprintln!("party-player-master failed to start: {error}");
    }
}
