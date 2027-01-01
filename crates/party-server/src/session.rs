//! Invite tokens, persisted guest sessions, signed cookies, constant-time comparison and crypto
//! helpers.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::http::{HeaderMap, header};
use party_core::ParticipantId;
use sha2::{Digest, Sha256};

use crate::error::ServerError;
use crate::storage::{
    DEFAULT_PREFERRED_PORT, PersistedSession, STATE_VERSION, StatePayload, load_state, save_state,
};

/// Number of random bytes in an invite token (rendered as 32 hex characters).
const TOKEN_BYTES: usize = 16;
/// Number of random bytes in a session id (rendered as 32 hex characters).
const SESSION_BYTES: usize = 16;
/// Number of random bytes in the server instance id (rendered as 32 hex characters).
const INSTANCE_BYTES: usize = 16;
/// Number of random bytes in the session signing secret (rendered as 64 hex characters).
const SIGNING_SECRET_BYTES: usize = 32;
/// Number of random bytes in the non-secret mDNS short id (rendered as 6 hex characters).
const SHORT_ID_BYTES: usize = 3;
/// Upper bound on concurrent guest sessions kept in memory and on disk.
pub(crate) const MAX_SESSIONS: usize = 4096;

/// Name of the `HttpOnly` session cookie.
pub(crate) const SESSION_COOKIE_NAME: &str = "pp_session";

/// Persistent browser lifetime of the guest session cookie (30 days), refreshed on valid session
/// exchange/re-exchange. Server-side revocation remains authoritative at deliberate party stop,
/// invite rotation and explicit revoke-all.
pub(crate) const SESSION_COOKIE_MAX_AGE_SECS: u64 = 30 * 24 * 60 * 60;

/// Generates a lowercase hex string from `bytes` cryptographically secure random bytes.
pub(crate) fn random_hex(bytes: usize) -> Result<String, ServerError> {
    let mut buffer = vec![0u8; bytes];
    getrandom::fill(&mut buffer).map_err(|err| ServerError::Random(err.to_string()))?;
    Ok(hex_encode(&buffer))
}

pub(crate) fn hex_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    out
}

pub(crate) fn hex_decode(value: &str) -> Option<Vec<u8>> {
    if !value.len().is_multiple_of(2) {
        return None;
    }
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let high = hex_nibble(pair[0])?;
        let low = hex_nibble(pair[1])?;
        out.push((high << 4) | low);
    }
    Some(out)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Computes HMAC-SHA-256 (RFC 2104) over `data` using `key`.
pub(crate) fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    const BLOCK_SIZE: usize = 64;
    let mut key_block = [0u8; BLOCK_SIZE];
    if key.len() > BLOCK_SIZE {
        let digest = Sha256::digest(key);
        key_block[..32].copy_from_slice(&digest);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }
    let mut inner_pad = [0x36u8; BLOCK_SIZE];
    let mut outer_pad = [0x5cu8; BLOCK_SIZE];
    for index in 0..BLOCK_SIZE {
        inner_pad[index] ^= key_block[index];
        outer_pad[index] ^= key_block[index];
    }
    let mut inner = Sha256::new();
    inner.update(inner_pad);
    inner.update(data);
    let inner_digest = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(outer_pad);
    outer.update(inner_digest);
    let digest = outer.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

/// Generates a fresh 32-hex-character invite token.
pub(crate) fn generate_invite_token() -> Result<String, ServerError> {
    random_hex(TOKEN_BYTES)
}

/// Generates a fresh 32-hex-character session id.
pub(crate) fn generate_session_id() -> Result<String, ServerError> {
    random_hex(SESSION_BYTES)
}

/// Generates a short, non-secret id used in mDNS names (6 lowercase hex characters).
pub(crate) fn generate_short_id() -> Result<String, ServerError> {
    random_hex(SHORT_ID_BYTES)
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

/// Compares two byte slices without short-circuiting on the first differing byte.
///
/// Length differences are not secret (tokens always have the same length), so only the
/// same-length case needs to be data-independent.
pub(crate) fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in left.iter().zip(right) {
        diff |= a ^ b;
    }
    std::hint::black_box(diff) == 0
}

/// Invite token wrapper whose `Debug` output never reveals the token.
#[derive(Clone)]
pub(crate) struct InviteToken(Arc<str>);

impl InviteToken {
    pub(crate) fn new(token: String) -> Self {
        Self(Arc::from(token))
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    /// Validates a candidate token using constant-time comparison.
    pub(crate) fn matches(&self, candidate: &str) -> bool {
        constant_time_eq(self.0.as_bytes(), candidate.as_bytes())
    }
}

impl std::fmt::Debug for InviteToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("InviteToken([redacted])")
    }
}

/// Session signing secret whose `Debug` output never reveals the key bytes.
#[derive(Clone)]
pub(crate) struct SessionSecret(Arc<[u8]>);

impl SessionSecret {
    pub(crate) fn generate() -> Result<Self, ServerError> {
        let hex = random_hex(SIGNING_SECRET_BYTES)?;
        Self::from_hex(&hex)
            .ok_or_else(|| ServerError::Random("could not decode signing secret".to_owned()))
    }

    pub(crate) fn from_hex(hex: &str) -> Option<Self> {
        if hex.len() != SIGNING_SECRET_BYTES * 2 {
            return None;
        }
        let bytes = hex_decode(hex)?;
        (bytes.len() == SIGNING_SECRET_BYTES).then(|| Self(Arc::from(bytes)))
    }

    pub(crate) fn to_hex(&self) -> String {
        hex_encode(&self.0)
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.0
    }
}

impl std::fmt::Debug for SessionSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SessionSecret([redacted])")
    }
}

/// Session identifier extracted from a validated session cookie.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SessionId(pub(crate) String);

struct Session {
    participant_id: Option<ParticipantId>,
    created_at_secs: u64,
    last_seen_secs: u64,
}

impl Session {
    fn to_persisted(&self, id: &str) -> PersistedSession {
        PersistedSession {
            id: id.to_owned(),
            participant: self
                .participant_id
                .as_ref()
                .map(|participant| participant.as_str().to_owned()),
            created_at_secs: self.created_at_secs,
            last_seen_secs: self.last_seen_secs,
        }
    }
}

struct SessionStoreInner {
    server_instance_id: String,
    preferred_port: Option<u16>,
    invite_token: InviteToken,
    signing_secret: SessionSecret,
    sessions: HashMap<String, Session>,
    path: Option<PathBuf>,
    default_preferred_port: u16,
}

impl SessionStoreInner {
    fn payload(&self) -> StatePayload {
        let mut sessions: Vec<PersistedSession> = self
            .sessions
            .iter()
            .map(|(id, session)| session.to_persisted(id))
            .collect();
        sessions.sort_by(|left, right| left.id.cmp(&right.id));
        StatePayload {
            version: STATE_VERSION,
            server_instance_id: self.server_instance_id.clone(),
            preferred_port: self.preferred_port,
            invite_token: self.invite_token.as_str().to_owned(),
            session_signing_secret: self.signing_secret.to_hex(),
            sessions,
        }
    }

    fn persist(&self) -> Result<(), ServerError> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        save_state(path, &self.payload())
    }
}

/// Guest session store with signed cookies and optional versioned persistence.
#[derive(Clone)]
pub(crate) struct SessionStore {
    inner: Arc<Mutex<SessionStoreInner>>,
}

impl std::fmt::Debug for SessionStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let sessions = self.lock().sessions.len();
        f.debug_struct("SessionStore")
            .field("sessions", &sessions)
            .field("secrets", &"[redacted]")
            .finish()
    }
}

impl SessionStore {
    /// Loads validated state from `state_path` (when configured), or generates fresh identity and
    /// secrets. Corrupt/tampered files are quarantined by the storage layer and replaced.
    pub(crate) fn load_or_new(
        state_path: Option<PathBuf>,
        config_preferred_port: Option<u16>,
    ) -> Result<Self, ServerError> {
        let config_preferred = config_preferred_port.filter(|port| *port != 0);
        let default_preferred_port = config_preferred.unwrap_or(DEFAULT_PREFERRED_PORT);
        let generate_fresh = || -> Result<SessionStoreInner, ServerError> {
            let instance_id = random_hex(INSTANCE_BYTES)?;
            let invite_token = generate_invite_token()?;
            let signing_secret = SessionSecret::generate()?;
            let preferred_port = if state_path.is_some() {
                Some(config_preferred.unwrap_or(DEFAULT_PREFERRED_PORT))
            } else {
                config_preferred
            };
            Ok(SessionStoreInner {
                server_instance_id: instance_id,
                preferred_port,
                invite_token: InviteToken::new(invite_token),
                signing_secret,
                sessions: HashMap::new(),
                path: state_path.clone(),
                default_preferred_port,
            })
        };

        let inner = if let Some(path) = &state_path {
            match load_state(path) {
                Some(loaded) => {
                    let preferred_port = loaded
                        .preferred_port
                        .or(config_preferred)
                        .or(Some(DEFAULT_PREFERRED_PORT));
                    let mut sessions = HashMap::with_capacity(loaded.sessions.len());
                    for session in loaded.sessions {
                        sessions.insert(
                            session.id,
                            Session {
                                participant_id: session
                                    .participant
                                    .map(party_core::ParticipantId::new),
                                created_at_secs: session.created_at_secs,
                                last_seen_secs: session.last_seen_secs,
                            },
                        );
                    }
                    SessionStoreInner {
                        server_instance_id: loaded.server_instance_id,
                        preferred_port,
                        invite_token: InviteToken::new(loaded.invite_token),
                        signing_secret: loaded.signing_secret,
                        sessions,
                        path: Some(path.clone()),
                        default_preferred_port,
                    }
                }
                None => generate_fresh()?,
            }
        } else {
            generate_fresh()?
        };

        let store = Self {
            inner: Arc::new(Mutex::new(inner)),
        };
        // Persist normalized/fresh state promptly. A transient write error must not prevent the
        // guest server from starting; explicit host operations report persistence errors.
        let _ = store.persist();
        Ok(store)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, SessionStoreInner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn persist(&self) -> Result<(), ServerError> {
        self.lock().persist()
    }

    /// Creates a session with no participant yet and returns its id.
    ///
    /// Returns `Ok(None)` when the session cap is reached.
    pub(crate) fn create(&self) -> Result<Option<String>, ServerError> {
        let mut guard = self.lock();
        if guard.sessions.len() >= MAX_SESSIONS {
            return Ok(None);
        }
        let session_id = generate_session_id()?;
        let now = now_unix_secs();
        guard.sessions.insert(
            session_id.clone(),
            Session {
                participant_id: None,
                created_at_secs: now,
                last_seen_secs: now,
            },
        );
        if let Err(err) = guard.persist() {
            guard.sessions.remove(&session_id);
            return Err(err);
        }
        Ok(Some(session_id))
    }

    #[cfg(test)]
    pub(crate) fn exists(&self, session_id: &str) -> bool {
        self.lock().sessions.contains_key(session_id)
    }

    pub(crate) fn participant(&self, session_id: &str) -> Option<ParticipantId> {
        self.lock()
            .sessions
            .get(session_id)
            .and_then(|session| session.participant_id.clone())
    }

    pub(crate) fn set_participant(&self, session_id: &str, participant: ParticipantId) -> bool {
        let mut guard = self.lock();
        let now = now_unix_secs();
        let updated = match guard.sessions.get_mut(session_id) {
            Some(session) => {
                session.participant_id = Some(participant);
                session.last_seen_secs = now;
                true
            }
            None => false,
        };
        if updated {
            let _ = guard.persist();
        }
        updated
    }

    #[cfg(test)]
    pub(crate) fn clear_participant(&self, session_id: &str) {
        let mut guard = self.lock();
        let changed = match guard.sessions.get_mut(session_id) {
            Some(session) if session.participant_id.is_some() => {
                session.participant_id = None;
                true
            }
            _ => false,
        };
        if changed {
            let _ = guard.persist();
        }
    }

    #[allow(dead_code)] // Retained for explicit host kick/revocation paths and session-store tests.
    pub(crate) fn remove_session(&self, session_id: &str) -> bool {
        let mut guard = self.lock();
        let removed = guard.sessions.remove(session_id).is_some();
        if removed {
            let _ = guard.persist();
        }
        removed
    }

    /// Removes every session bound to `participant` and returns their ids.
    pub(crate) fn remove_sessions_for_participant(&self, participant: &str) -> Vec<String> {
        let mut guard = self.lock();
        let ids: Vec<String> = guard
            .sessions
            .iter()
            .filter(|(_, session)| {
                session
                    .participant_id
                    .as_ref()
                    .is_some_and(|current| current.as_str() == participant)
            })
            .map(|(id, _)| id.clone())
            .collect();
        if !ids.is_empty() {
            for id in &ids {
                guard.sessions.remove(id);
            }
            let _ = guard.persist();
        }
        ids
    }

    pub(crate) fn revoke_all(&self) -> Result<(), ServerError> {
        let mut guard = self.lock();
        guard.sessions.clear();
        guard.persist()
    }

    pub(crate) fn matches_invite(&self, candidate: &str) -> bool {
        self.lock().invite_token.matches(candidate)
    }

    pub(crate) fn invite_token_string(&self) -> String {
        self.lock().invite_token.as_str().to_owned()
    }

    pub(crate) fn rotate_invite_token(&self, token: String) -> Result<(), ServerError> {
        let mut guard = self.lock();
        let previous = guard.invite_token.clone();
        guard.invite_token = InviteToken::new(token);
        if let Err(err) = guard.persist() {
            guard.invite_token = previous;
            return Err(err);
        }
        Ok(())
    }

    pub(crate) fn server_instance_id(&self) -> String {
        self.lock().server_instance_id.clone()
    }

    pub(crate) fn preferred_port(&self) -> Option<u16> {
        self.lock().preferred_port
    }

    /// Resets the persisted preferred port to the configured/default port (`43123` by default).
    pub(crate) fn reset_preferred_port(&self) -> Result<Option<u16>, ServerError> {
        let mut guard = self.lock();
        let target = guard.default_preferred_port;
        let previous = guard.preferred_port;
        guard.preferred_port = Some(target);
        if let Err(err) = guard.persist() {
            guard.preferred_port = previous;
            return Err(err);
        }
        Ok(Some(target))
    }

    /// Builds the `Set-Cookie` value for `session_id` using the persisted signing secret.
    pub(crate) fn cookie_value(&self, session_id: &str) -> String {
        let guard = self.lock();
        session_cookie_value(&guard.signing_secret, session_id)
    }

    /// Validates a raw session cookie value (`<session_id>.<mac>`) and checks that the session
    /// still exists (unknown and revoked sessions are rejected).
    pub(crate) fn validate_cookie(&self, raw: &str) -> Option<String> {
        let (session_id, mac) = parse_signed_cookie(raw)?;
        if session_id.len() != SESSION_BYTES * 2
            || !session_id
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return None;
        }
        let mut guard = self.lock();
        let expected = session_mac(&guard.signing_secret, session_id);
        if !constant_time_eq(expected.as_bytes(), mac.as_bytes()) {
            return None;
        }
        if !guard.sessions.contains_key(session_id) {
            return None;
        }
        // Keep the in-memory last-seen value fresh; mutations such as session creation,
        // participant binding, token rotation and revocation are persisted promptly.
        let now = now_unix_secs();
        if let Some(session) = guard.sessions.get_mut(session_id) {
            session.last_seen_secs = now;
        }
        Some(session_id.to_owned())
    }

    #[cfg(test)]
    pub(crate) fn new_ephemeral() -> Result<Self, ServerError> {
        Self::load_or_new(None, None)
    }

    /// Signs an arbitrary raw session id (test/introspection helper for persisted state).
    #[cfg(test)]
    pub(crate) fn signed_cookie(&self, session_id: &str) -> String {
        let guard = self.lock();
        signed_session_value(&guard.signing_secret, session_id)
    }
}

fn session_mac(secret: &SessionSecret, session_id: &str) -> String {
    let mut data = Vec::with_capacity(15 + session_id.len());
    data.extend_from_slice(b"pp-session-v1:");
    data.extend_from_slice(session_id.as_bytes());
    hex_encode(&hmac_sha256(secret.bytes(), &data))
}

fn signed_session_value(secret: &SessionSecret, session_id: &str) -> String {
    format!("{session_id}.{}", session_mac(secret, session_id))
}

fn parse_signed_cookie(raw: &str) -> Option<(&str, &str)> {
    let (session_id, mac) = raw.split_once('.')?;
    if session_id.is_empty() || mac.is_empty() || mac.contains('.') {
        return None;
    }
    Some((session_id, mac))
}

/// Builds the signed persistent `Set-Cookie` value for a guest session.
///
/// The cookie keeps `HttpOnly; SameSite=Strict; Path=/` and intentionally omits `Secure`
/// because the LAN listener is plain HTTP. `Max-Age` keeps it alive across browser/WebView
/// process kills for the lifetime of the party; server-side revocation still rejects it with
/// `401` and active sockets are closed with terminal codes.
pub(crate) fn session_cookie_value(secret: &SessionSecret, session_id: &str) -> String {
    format!(
        "{SESSION_COOKIE_NAME}={}; HttpOnly; SameSite=Strict; Path=/; Max-Age={SESSION_COOKIE_MAX_AGE_SECS}",
        signed_session_value(secret, session_id)
    )
}

/// Extracts the raw `pp_session` cookie value (signed `session_id.mac`) from raw `Cookie` header
/// values.
pub(crate) fn session_id_from_cookie_headers<'a>(
    cookies: impl IntoIterator<Item = &'a str>,
) -> Option<String> {
    for header in cookies {
        for pair in header.split(';') {
            let pair = pair.trim();
            if let Some((name, value)) = pair.split_once('=')
                && name.trim() == SESSION_COOKIE_NAME
            {
                let value = value.trim();
                if !value.is_empty() {
                    return Some(value.to_owned());
                }
            }
        }
    }
    None
}

/// Extracts the raw guest session cookie value from HTTP request headers.
pub(crate) fn session_id_from_headers(headers: &HeaderMap) -> Option<String> {
    let mut values = Vec::new();
    for value in headers.get_all(header::COOKIE) {
        if let Ok(text) = value.to_str() {
            values.push(text);
        }
    }
    session_id_from_cookie_headers(values)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invite_tokens_are_32_lowercase_hex_chars_and_unique() {
        let first = generate_invite_token().expect("token");
        let second = generate_invite_token().expect("token");
        assert_eq!(first.len(), 32);
        assert!(
            first
                .chars()
                .all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase())
        );
        assert_ne!(first, second);

        let session = generate_session_id().expect("session");
        assert_eq!(session.len(), 32);
        assert_ne!(session, first);

        let short = generate_short_id().expect("short id");
        assert_eq!(short.len(), 6);
        assert!(short.chars().all(|ch| ch.is_ascii_hexdigit()));
        assert!(!first.contains(&short));
    }

    #[test]
    fn constant_time_comparison_and_token_matching() {
        assert!(constant_time_eq(b"abcdef", b"abcdef"));
        assert!(!constant_time_eq(b"abcdef", b"abcdeg"));
        assert!(!constant_time_eq(b"abcdef", b"abcde"));
        assert!(!constant_time_eq(b"", b"a"));

        let token = generate_invite_token().expect("token");
        let wrapper = InviteToken::new(token.clone());
        assert!(wrapper.matches(&token));
        assert!(!wrapper.matches(&token[..31]));
        assert!(!wrapper.matches(""));
        let mut tampered = token.clone().into_bytes();
        tampered[0] = if tampered[0] == b'0' { b'1' } else { b'0' };
        let tampered = String::from_utf8(tampered).expect("utf8");
        assert!(!wrapper.matches(&tampered));
        assert_eq!(format!("{wrapper:?}"), "InviteToken([redacted])");
        assert!(!format!("{wrapper:?}").contains(&token));
    }

    #[test]
    fn cookie_value_is_signed_persistent_http_only_and_strict() {
        let secret = SessionSecret::generate().expect("secret");
        let signed = signed_session_value(&secret, "abc123");
        let value = session_cookie_value(&secret, "abc123");
        assert_eq!(
            value,
            format!("pp_session={signed}; HttpOnly; SameSite=Strict; Path=/; Max-Age=2592000")
        );
        assert_eq!(SESSION_COOKIE_MAX_AGE_SECS, 30 * 24 * 60 * 60);
        assert!(value.contains("pp_session=abc123."));
        assert!(value.contains("Max-Age=2592000"));
        assert!(!value.contains("Secure"));
        assert_eq!(format!("{secret:?}"), "SessionSecret([redacted])");
        assert!(!format!("{secret:?}").contains(&secret.to_hex()));
    }

    #[test]
    fn cookie_headers_are_parsed_across_multiple_headers() {
        assert_eq!(
            session_id_from_cookie_headers(["theme=dark; pp_session=deadbeef.sig; other=1"]),
            Some("deadbeef.sig".to_owned())
        );
        assert_eq!(
            session_id_from_cookie_headers(["a=b", "pp_session=one.a", "pp_session=two.b"]),
            Some("one.a".to_owned())
        );
        assert_eq!(session_id_from_cookie_headers(["pp_session="]), None);
        assert_eq!(session_id_from_cookie_headers(["other_session=abc"]), None);
        assert_eq!(session_id_from_cookie_headers(["garbage"]), None);
        assert_eq!(session_id_from_cookie_headers(Vec::<&str>::new()), None);
    }

    #[test]
    fn signed_cookie_validation_rejects_tampering_and_unknown_sessions() {
        let store = SessionStore::load_or_new(None, None).expect("store");
        let session_id = store.create().expect("create").expect("capacity");
        let signed = store.signed_cookie(&session_id);
        assert!(store.validate_cookie(&signed).is_some());
        assert_eq!(
            store.validate_cookie(&signed).as_deref(),
            Some(session_id.as_str())
        );

        let mut tampered = signed.clone().into_bytes();
        let last = tampered.len() - 1;
        tampered[last] = if tampered[last] == b'0' { b'1' } else { b'0' };
        let tampered = String::from_utf8(tampered).expect("utf8");
        assert!(store.validate_cookie(&tampered).is_none());
        assert!(store.validate_cookie("not-a-cookie").is_none());
        assert!(
            store
                .validate_cookie(&format!("{session_id}.{}", "0".repeat(64)))
                .is_none()
        );
        let unknown = format!("{}.{}", "0".repeat(32), "0".repeat(64));
        assert!(store.validate_cookie(&unknown).is_none());

        store.remove_session(&session_id);
        assert!(store.validate_cookie(&signed).is_none());
    }

    #[test]
    fn session_store_tracks_participant_lifecycle() {
        let store = SessionStore::new_ephemeral().expect("store");
        let session_id = store.create().expect("create").expect("capacity");
        assert!(store.exists(&session_id));
        assert_eq!(store.participant(&session_id), None);

        let participant = ParticipantId::new("p-0");
        assert!(store.set_participant(&session_id, participant.clone()));
        assert_eq!(store.participant(&session_id), Some(participant));
        store.clear_participant(&session_id);
        assert_eq!(store.participant(&session_id), None);

        assert!(!store.set_participant("unknown", ParticipantId::new("p-1")));
        assert!(!store.exists("unknown"));
    }

    #[test]
    fn session_store_enforces_the_session_cap() {
        let store = SessionStore::new_ephemeral().expect("store");
        for _ in 0..MAX_SESSIONS {
            assert!(store.create().expect("create").is_some());
        }
        assert!(store.create().expect("create at cap").is_none());
    }

    #[test]
    fn hmac_sha256_matches_known_vector() {
        // RFC 4231 test case 1.
        let key = [0x0b; 20];
        let digest = hmac_sha256(&key, b"Hi There");
        assert_eq!(
            hex_encode(&digest),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
    }
}
