//! Versioned, atomically written guest-server state persistence.
//!
//! The persisted file contains the stable server instance id, the preferred port, the invite
//! token, the session cookie signing secret and guest session records. Files are written with a
//! keyed integrity digest and restrictive permissions, and corrupt/tampered files are quarantined
//! and replaced with fresh state without exposing their contents.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::ServerError;
use crate::session::{
    SessionSecret, constant_time_eq, hex_decode, hex_encode, hmac_sha256, random_hex,
};

/// Current persisted state schema version.
pub(crate) const STATE_VERSION: u32 = 1;

/// Preferred guest-server port used when persisted state has no explicit preference.
pub(crate) const DEFAULT_PREFERRED_PORT: u16 = 43123;

/// One persisted guest session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PersistedSession {
    /// Session identifier (32 lowercase hex characters).
    pub(crate) id: String,
    /// Participant currently bound to the session, when any.
    #[serde(default)]
    pub(crate) participant: Option<String>,
    /// Unix timestamp (seconds) when the session was created.
    #[serde(default)]
    pub(crate) created_at_secs: u64,
    /// Unix timestamp (seconds) of the last authenticated activity.
    #[serde(default)]
    pub(crate) last_seen_secs: u64,
}

/// Unsigned payload used both for persistence and integrity verification.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct StatePayload {
    pub(crate) version: u32,
    pub(crate) server_instance_id: String,
    #[serde(default)]
    pub(crate) preferred_port: Option<u16>,
    pub(crate) invite_token: String,
    pub(crate) session_signing_secret: String,
    #[serde(default)]
    pub(crate) sessions: Vec<PersistedSession>,
}

impl std::fmt::Debug for StatePayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StatePayload")
            .field("version", &self.version)
            .field("server_instance_id", &self.server_instance_id)
            .field("preferred_port", &self.preferred_port)
            .field("invite_token", &"[redacted]")
            .field("session_signing_secret", &"[redacted]")
            .field("sessions", &self.sessions.len())
            .finish()
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct StateFile {
    version: u32,
    server_instance_id: String,
    #[serde(default)]
    preferred_port: Option<u16>,
    invite_token: String,
    #[serde(alias = "signing_secret")]
    session_signing_secret: String,
    #[serde(default)]
    sessions: Vec<PersistedSession>,
    integrity: String,
}

/// Validated state loaded from disk.
pub(crate) struct LoadedState {
    pub(crate) server_instance_id: String,
    pub(crate) preferred_port: Option<u16>,
    pub(crate) invite_token: String,
    pub(crate) signing_secret: SessionSecret,
    pub(crate) sessions: Vec<PersistedSession>,
}

/// Loads and validates persisted state, quarantining corrupt or tampered files.
///
/// Returns `None` when the file does not exist or could not be trusted; in the latter case the
/// original file is moved aside as `<name>.corrupt` so it never blocks startup.
pub(crate) fn load_state(path: &Path) -> Option<LoadedState> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return None,
        Err(_) => {
            quarantine(path);
            return None;
        }
    };
    parse_state(&bytes).or_else(|| {
        quarantine(path);
        None
    })
}

fn parse_state(bytes: &[u8]) -> Option<LoadedState> {
    let file: StateFile = serde_json::from_slice(bytes).ok()?;
    if file.version != STATE_VERSION {
        return None;
    }
    let payload = StatePayload {
        version: file.version,
        server_instance_id: file.server_instance_id.clone(),
        preferred_port: file.preferred_port,
        invite_token: file.invite_token.clone(),
        session_signing_secret: file.session_signing_secret.clone(),
        sessions: file.sessions.clone(),
    };
    validate_payload(&payload)?;
    let secret_bytes = hex_decode(&file.session_signing_secret)?;
    if secret_bytes.len() != 32 {
        return None;
    }
    let expected = hex_encode(&hmac_sha256(
        &secret_bytes,
        &canonical_payload(&payload).ok()?,
    ));
    if !constant_time_eq(expected.as_bytes(), file.integrity.as_bytes()) {
        return None;
    }
    let secret = SessionSecret::from_hex(&file.session_signing_secret)?;
    Some(LoadedState {
        server_instance_id: file.server_instance_id,
        preferred_port: file.preferred_port,
        invite_token: file.invite_token,
        signing_secret: secret,
        sessions: file.sessions,
    })
}

fn validate_payload(payload: &StatePayload) -> Option<()> {
    if payload.version != STATE_VERSION {
        return None;
    }
    if payload.server_instance_id.is_empty()
        || payload.server_instance_id.len() > 128
        || !payload
            .server_instance_id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'-' || byte == b'_')
    {
        return None;
    }
    if !is_hex_id(&payload.invite_token, 32) {
        return None;
    }
    if !is_hex_id(&payload.session_signing_secret, 64) {
        return None;
    }
    if payload.preferred_port == Some(0) {
        return None;
    }
    if payload.sessions.len() > crate::session::MAX_SESSIONS {
        return None;
    }
    let mut seen = std::collections::HashSet::with_capacity(payload.sessions.len());
    for session in &payload.sessions {
        if !is_hex_id(&session.id, 32) || !seen.insert(session.id.as_str()) {
            return None;
        }
        if let Some(participant) = &session.participant
            && (participant.is_empty()
                || participant.len() > 128
                || participant.chars().any(char::is_control))
        {
            return None;
        }
    }
    Some(())
}

fn is_hex_id(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn canonical_payload(payload: &StatePayload) -> Result<Vec<u8>, ServerError> {
    let mut sorted = payload.clone();
    sorted
        .sessions
        .sort_by(|left, right| left.id.cmp(&right.id));
    serde_json::to_vec(&sorted)
        .map_err(|err| ServerError::State(format!("could not encode state: {err}")))
}

/// Atomically writes the versioned state payload with restrictive permissions.
pub(crate) fn save_state(path: &Path, payload: &StatePayload) -> Result<(), ServerError> {
    let secret_bytes = hex_decode(&payload.session_signing_secret)
        .ok_or_else(|| ServerError::State("invalid signing secret".to_owned()))?;
    let mut signed_payload = payload.clone();
    signed_payload
        .sessions
        .sort_by(|left, right| left.id.cmp(&right.id));
    validate_payload(&signed_payload)
        .ok_or_else(|| ServerError::State("invalid state payload".to_owned()))?;
    let integrity = hex_encode(&hmac_sha256(
        &secret_bytes,
        &serde_json::to_vec(&signed_payload)
            .map_err(|err| ServerError::State(format!("could not encode state: {err}")))?,
    ));
    let file = StateFile {
        version: signed_payload.version,
        server_instance_id: signed_payload.server_instance_id,
        preferred_port: signed_payload.preferred_port,
        invite_token: signed_payload.invite_token,
        session_signing_secret: signed_payload.session_signing_secret,
        sessions: signed_payload.sessions,
        integrity,
    };
    let encoded = serde_json::to_vec_pretty(&file)
        .map_err(|err| ServerError::State(format!("could not encode state: {err}")))?;

    let parent_option = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty());
    let parent = parent_option.unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)
        .map_err(|err| ServerError::State(format!("could not create state directory: {err}")))?;
    if parent_option.is_some() {
        restrict_directory(parent)?;
    }

    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("server-state");
    let temp_suffix = random_hex(6).map_err(|err| ServerError::State(err.to_string()))?;
    let temp_path = parent.join(format!(".{file_name}.tmp-{temp_suffix}"));

    let write_result = (|| -> std::io::Result<()> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut temp = options.open(&temp_path)?;
        temp.write_all(&encoded)?;
        temp.sync_all()?;
        drop(temp);
        restrict_file(&temp_path)?;
        fs::rename(&temp_path, path)?;
        restrict_file(path)?;
        Ok(())
    })();

    if let Err(err) = write_result {
        let _ = fs::remove_file(&temp_path);
        return Err(ServerError::State(format!(
            "could not write state file: {err}"
        )));
    }
    Ok(())
}

fn quarantine(path: &Path) {
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("server-state");
    let quarantine_path: PathBuf = path.with_file_name(format!(".{file_name}.corrupt"));
    let _ = fs::remove_file(&quarantine_path);
    if fs::rename(path, &quarantine_path).is_ok() {
        let _ = restrict_file(&quarantine_path);
    }
}

#[cfg(unix)]
fn restrict_directory(path: &Path) -> Result<(), ServerError> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        .map_err(|err| ServerError::State(format!("could not secure state directory: {err}")))
}

#[cfg(not(unix))]
fn restrict_directory(_path: &Path) -> Result<(), ServerError> {
    Ok(())
}

#[cfg(unix)]
fn restrict_file(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
}

#[cfg(not(unix))]
fn restrict_file(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::generate_invite_token;

    fn payload() -> StatePayload {
        let token = generate_invite_token().expect("token");
        StatePayload {
            version: STATE_VERSION,
            server_instance_id: "0123456789abcdef0123456789abcdef".to_owned(),
            preferred_port: Some(43123),
            invite_token: token,
            session_signing_secret: "abcdef0123456789".repeat(4),
            sessions: vec![PersistedSession {
                id: "11111111111111111111111111111111".to_owned(),
                participant: Some("p-0".to_owned()),
                created_at_secs: 10,
                last_seen_secs: 20,
            }],
        }
    }

    #[test]
    fn payload_validation_rejects_malformed_fields() {
        let valid = payload();
        assert!(validate_payload(&valid).is_some());

        let mut bad_version = valid.clone();
        bad_version.version = 2;
        assert!(validate_payload(&bad_version).is_none());

        let mut bad_token = valid.clone();
        bad_token.invite_token = "not-hex".to_owned();
        assert!(validate_payload(&bad_token).is_none());

        let mut bad_secret = valid.clone();
        bad_secret.session_signing_secret = "abcd".to_owned();
        assert!(validate_payload(&bad_secret).is_none());

        let mut bad_port = valid.clone();
        bad_port.preferred_port = Some(0);
        assert!(validate_payload(&bad_port).is_none());

        let mut bad_session = valid;
        bad_session.sessions[0].id = "bad".to_owned();
        assert!(validate_payload(&bad_session).is_none());
    }

    #[test]
    fn debug_redacts_secrets_and_tampering_fails_parse() {
        let mut payload = payload();
        let debug = format!("{payload:?}");
        assert!(!debug.contains(&payload.invite_token));
        assert!(!debug.contains(&payload.session_signing_secret));
        assert!(debug.contains("[redacted]"));

        let secret = hex_decode(&payload.session_signing_secret).expect("secret");
        let integrity = hex_encode(&hmac_sha256(
            &secret,
            &canonical_payload(&payload).expect("payload"),
        ));
        let file = StateFile {
            version: payload.version,
            server_instance_id: payload.server_instance_id.clone(),
            preferred_port: payload.preferred_port,
            invite_token: payload.invite_token.clone(),
            session_signing_secret: payload.session_signing_secret.clone(),
            sessions: payload.sessions.clone(),
            integrity,
        };
        let encoded = serde_json::to_vec(&file).expect("json");
        assert!(parse_state(&encoded).is_some());

        payload.invite_token = "0".repeat(32);
        let mut tampered = file;
        tampered.invite_token = payload.invite_token;
        let encoded = serde_json::to_vec(&tampered).expect("json");
        assert!(parse_state(&encoded).is_none());
    }
}
