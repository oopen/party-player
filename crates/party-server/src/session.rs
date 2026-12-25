//! Invite tokens, guest sessions, constant-time comparison and session cookie helpers.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use axum::http::{HeaderMap, header};
use party_core::ParticipantId;

use crate::error::ServerError;

/// Number of random bytes in an invite token (rendered as 32 hex characters).
const TOKEN_BYTES: usize = 16;
/// Number of random bytes in a session id (rendered as 32 hex characters).
const SESSION_BYTES: usize = 16;
/// Number of random bytes in the non-secret mDNS short id (rendered as 6 hex characters).
const SHORT_ID_BYTES: usize = 3;
/// Upper bound on concurrent guest sessions kept in memory.
const MAX_SESSIONS: usize = 4096;

/// Name of the `HttpOnly` session cookie.
pub(crate) const SESSION_COOKIE_NAME: &str = "pp_session";

/// Generates a lowercase hex string from `bytes` cryptographically secure random bytes.
pub(crate) fn random_hex(bytes: usize) -> Result<String, ServerError> {
    let mut buffer = vec![0u8; bytes];
    getrandom::fill(&mut buffer).map_err(|err| ServerError::Random(err.to_string()))?;
    Ok(hex_encode(&buffer))
}

fn hex_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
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

/// Session identifier extracted from a validated session cookie.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SessionId(pub(crate) String);

#[derive(Debug)]
struct Session {
    participant_id: Option<ParticipantId>,
}

/// In-memory guest session store.
#[derive(Clone, Debug, Default)]
pub(crate) struct SessionStore {
    sessions: Arc<Mutex<HashMap<String, Session>>>,
}

impl SessionStore {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Session>> {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Creates a session with no participant yet and returns its id.
    ///
    /// Returns `Ok(None)` when the session cap is reached.
    pub(crate) fn create(&self) -> Result<Option<String>, ServerError> {
        let mut guard = self.lock();
        if guard.len() >= MAX_SESSIONS {
            return Ok(None);
        }
        let session_id = generate_session_id()?;
        guard.insert(
            session_id.clone(),
            Session {
                participant_id: None,
            },
        );
        Ok(Some(session_id))
    }

    pub(crate) fn exists(&self, session_id: &str) -> bool {
        self.lock().contains_key(session_id)
    }

    pub(crate) fn participant(&self, session_id: &str) -> Option<ParticipantId> {
        self.lock()
            .get(session_id)
            .and_then(|session| session.participant_id.clone())
    }

    pub(crate) fn set_participant(&self, session_id: &str, participant: ParticipantId) -> bool {
        match self.lock().get_mut(session_id) {
            Some(session) => {
                session.participant_id = Some(participant);
                true
            }
            None => false,
        }
    }

    pub(crate) fn clear_participant(&self, session_id: &str) {
        if let Some(session) = self.lock().get_mut(session_id) {
            session.participant_id = None;
        }
    }
}

/// Builds the `Set-Cookie` value for a guest session.
///
/// `Secure` is intentionally omitted: LAN access is plain HTTP. A TLS-terminating tunnel in front
/// of the server is expected to enforce HTTPS on its public endpoint and may add `Secure` itself.
pub(crate) fn session_cookie_value(session_id: &str) -> String {
    format!("{SESSION_COOKIE_NAME}={session_id}; HttpOnly; SameSite=Strict; Path=/")
}

/// Extracts the guest session id from raw `Cookie` header values.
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

/// Extracts the guest session id from HTTP request headers.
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
    fn cookie_value_is_http_only_and_strict() {
        let value = session_cookie_value("abc123");
        assert_eq!(
            value,
            "pp_session=abc123; HttpOnly; SameSite=Strict; Path=/"
        );
        assert!(!value.contains("Secure"));
    }

    #[test]
    fn cookie_headers_are_parsed_across_multiple_headers() {
        assert_eq!(
            session_id_from_cookie_headers(["theme=dark; pp_session=deadbeef; other=1"]),
            Some("deadbeef".to_owned())
        );
        assert_eq!(
            session_id_from_cookie_headers(["a=b", "pp_session=one", "pp_session=two"]),
            Some("one".to_owned())
        );
        assert_eq!(session_id_from_cookie_headers(["pp_session="]), None);
        assert_eq!(session_id_from_cookie_headers(["other_session=abc"]), None);
        assert_eq!(session_id_from_cookie_headers(["garbage"]), None);
        assert_eq!(session_id_from_cookie_headers(Vec::<&str>::new()), None);
    }

    #[test]
    fn session_store_tracks_participant_lifecycle() {
        let store = SessionStore::new();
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
}
