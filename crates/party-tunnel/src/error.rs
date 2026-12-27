//! Errors and bounded, redacted detail strings.

use std::time::Duration;

use thiserror::Error;

/// Maximum number of characters kept from external error output or status details.
pub const MAX_DETAIL_CHARS: usize = 512;

const REDACTED: &str = "[redacted]";
const REDACTED_URL: &str = "[redacted-url]";

/// Keys whose values must never appear in logs, errors or status details.
const SENSITIVE_KEYS: &[&str] = &[
    "authorization",
    "bearer",
    "invite",
    "token",
    "secret",
    "password",
    "passwd",
    "session",
    "cookie",
    "credential",
    "private_key",
    "private-key",
    "api_key",
    "api-key",
    "apikey",
    "access_key",
    "access-key",
];

/// Errors returned by tunnel providers and managers.
#[derive(Debug, Error)]
pub enum TunnelError {
    /// The OpenTunnel CLI binary could not be located.
    #[error("OpenTunnel binary not found: {binary}")]
    BinaryNotFound {
        /// Binary name or path that was looked up.
        binary: String,
    },

    /// The provider is not supported on this platform.
    #[error("OpenTunnel is not supported on this platform")]
    UnsupportedPlatform,

    /// An external process failed; stderr is bounded and redacted.
    #[error("OpenTunnel command failed (program {program}, status {status:?}): {stderr}")]
    ProcessFailed {
        /// Program that was executed.
        program: String,
        /// Exit code when the process exited normally.
        status: Option<i32>,
        /// Bounded, redacted stderr excerpt.
        stderr: String,
    },

    /// A provider returned a URL that is not a safe HTTPS URL.
    #[error("invalid tunnel URL: {reason}")]
    InvalidUrl {
        /// Why the URL was rejected (never the raw URL, which may carry secrets).
        reason: String,
    },

    /// An operation exceeded its bounded timeout.
    #[error("OpenTunnel timed out during {operation} after {after:?}")]
    Timeout {
        /// Operation that timed out.
        operation: &'static str,
        /// Configured bound.
        after: Duration,
    },

    /// No tunnel is active.
    #[error("no tunnel is currently running")]
    NotRunning,

    /// A tunnel is already active.
    #[error("a tunnel is already active")]
    AlreadyRunning,

    /// The request is malformed (port, route name, profile or lease).
    #[error("invalid tunnel request: {reason}")]
    InvalidInput {
        /// Bounded explanation.
        reason: String,
    },

    /// The embedded OpenTunnel client failed.
    #[error("OpenTunnel {operation} failed: {message}")]
    Provider {
        /// Operation that failed.
        operation: &'static str,
        /// Bounded, redacted failure detail.
        message: String,
    },

    /// Filesystem, runtime or network-independent I/O failure.
    #[error("tunnel I/O error: {0}")]
    Io(#[from] std::io::Error),
}

impl TunnelError {
    /// Builds a process failure with bounded, redacted stderr.
    pub fn process_failed(program: impl Into<String>, status: Option<i32>, stderr: &str) -> Self {
        let program = program.into();
        Self::ProcessFailed {
            program: truncate_chars(program.trim(), 128),
            status,
            stderr: sanitize_detail(stderr),
        }
    }

    pub(crate) fn provider(operation: &'static str, detail: &str) -> Self {
        Self::Provider {
            operation,
            message: sanitize_detail(detail),
        }
    }

    pub(crate) fn invalid_input(reason: impl Into<String>) -> Self {
        Self::InvalidInput {
            reason: sanitize_detail(&reason.into()),
        }
    }
}

/// Makes an external detail string safe to log or expose in status: strips control
/// characters, redacts tokens/secrets/invite URLs, and bounds the result.
pub fn sanitize_detail(input: &str) -> String {
    let cleaned: String = input
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect();
    let redacted = redact_key_values(&redact_bearer(&redact_urls(&cleaned)));
    truncate_chars(redacted.trim(), MAX_DETAIL_CHARS)
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    if max_chars <= 3 {
        return text.chars().take(max_chars).collect();
    }
    let mut out: String = text.chars().take(max_chars - 3).collect();
    out.push_str("...");
    out
}

fn find_ascii_ci(haystack: &str, needle: &str) -> Option<usize> {
    let haystack = haystack.as_bytes();
    let needle = needle.as_bytes();
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle))
}

fn redact_urls(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0;
    while cursor < input.len() {
        let rest = &input[cursor..];
        let next_https = find_ascii_ci(rest, "https://");
        let next_http = find_ascii_ci(rest, "http://");
        let relative = match (next_https, next_http) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => {
                out.push_str(rest);
                break;
            }
        };
        let start = cursor + relative;
        out.push_str(&input[cursor..start]);
        let end = scan_url_end(input, start);
        let url = &input[start..end];
        if url_has_secret(url) {
            out.push_str(REDACTED_URL);
        } else {
            out.push_str(url);
        }
        cursor = end;
    }
    out
}

fn scan_url_end(input: &str, start: usize) -> usize {
    for (offset, character) in input[start..].char_indices() {
        if character.is_whitespace()
            || character.is_control()
            || matches!(character, '"' | '\'' | '<' | '>' | ')' | ']' | '}')
        {
            return start + offset;
        }
    }
    input.len()
}

fn url_has_secret(url: &str) -> bool {
    if url.contains('#') || url.contains('?') || url.contains('@') {
        return true;
    }
    let lower = url.to_ascii_lowercase();
    [
        "invite", "token", "secret", "session", "auth", "bearer", "password",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn redact_bearer(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0;
    while let Some(relative) = find_ascii_ci(&input[cursor..], "bearer") {
        let start = cursor + relative;
        let after_key = start + "bearer".len();
        out.push_str(&input[cursor..after_key]);
        let bytes = input.as_bytes();
        let mut value_start = after_key;
        while value_start < bytes.len() && bytes[value_start].is_ascii_whitespace() {
            value_start += 1;
        }
        if value_start > after_key && value_start < bytes.len() {
            out.push_str(&input[after_key..value_start]);
            let value_end = scan_value_end(input, value_start, None);
            if value_end > value_start {
                out.push_str(REDACTED);
                cursor = value_end;
                continue;
            }
            cursor = value_start;
            continue;
        }
        cursor = after_key;
    }
    out.push_str(&input[cursor..]);
    out
}

fn redact_key_values(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut copy_from = 0;
    let mut search_from = 0;
    while search_from < input.len() {
        let Some((_, key_end)) = find_next_sensitive_key(input, search_from) else {
            break;
        };
        let Some((value_start, value_end)) = parse_key_value(input, key_end) else {
            search_from = key_end;
            continue;
        };
        if value_start < copy_from {
            search_from = key_end;
            continue;
        }
        out.push_str(&input[copy_from..value_start]);
        out.push_str(REDACTED);
        copy_from = value_end;
        search_from = value_end;
    }
    out.push_str(&input[copy_from..]);
    out
}

fn find_next_sensitive_key(input: &str, from: usize) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize, usize)> = None;
    for key in SENSITIVE_KEYS {
        if let Some(relative) = find_ascii_ci(&input[from..], key) {
            let start = from + relative;
            let end = start + key.len();
            let replace = match best {
                None => true,
                Some((best_start, best_end, _)) => {
                    start < best_start || (start == best_start && end > best_end)
                }
            };
            if replace {
                best = Some((start, end, key.len()));
            }
        }
    }
    best.map(|(start, end, _)| (start, end))
}

fn parse_key_value(input: &str, key_end: usize) -> Option<(usize, usize)> {
    let bytes = input.as_bytes();
    let mut cursor = key_end;
    while cursor < bytes.len() && (bytes[cursor] == b' ' || bytes[cursor] == b'\t') {
        cursor += 1;
    }
    if cursor < bytes.len() && (bytes[cursor] == b'"' || bytes[cursor] == b'\'') {
        cursor += 1;
    }
    while cursor < bytes.len() && (bytes[cursor] == b' ' || bytes[cursor] == b'\t') {
        cursor += 1;
    }
    if cursor >= bytes.len() || (bytes[cursor] != b'=' && bytes[cursor] != b':') {
        return None;
    }
    cursor += 1;
    while cursor < bytes.len() && (bytes[cursor] == b' ' || bytes[cursor] == b'\t') {
        cursor += 1;
    }
    if cursor >= bytes.len() {
        return None;
    }
    let quote = match bytes[cursor] {
        b'"' => Some('"'),
        b'\'' => Some('\''),
        _ => None,
    };
    if quote.is_some() {
        cursor += 1;
    }
    let value_start = cursor;
    let value_end = scan_value_end(input, value_start, quote);
    if value_end <= value_start {
        return None;
    }
    Some((value_start, value_end))
}

fn scan_value_end(input: &str, start: usize, quote: Option<char>) -> usize {
    for (offset, character) in input[start..].char_indices() {
        match quote {
            Some(delimiter) if character == delimiter => return start + offset,
            Some(_) => {}
            None => {
                if character.is_whitespace()
                    || character.is_control()
                    || matches!(character, '"' | '\'' | ',' | ';' | '&' | ')' | ']' | '}')
                {
                    return start + offset;
                }
            }
        }
    }
    input.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_key_values() {
        let detail = sanitize_detail("failed token=abc123 secret: hunter2 password=pw ok");
        assert!(!detail.contains("abc123"));
        assert!(!detail.contains("hunter2"));
        assert!(!detail.contains("pw"));
        assert!(detail.contains("[redacted]"));
        assert!(detail.contains("ok"));
    }

    #[test]
    fn redacts_bearer_tokens_and_authorization_headers() {
        let detail = sanitize_detail("Authorization: Bearer abc.def-123");
        assert!(!detail.contains("abc.def-123"));
    }

    #[test]
    fn redacts_json_and_query_tokens() {
        let detail = sanitize_detail(r#"{"accessToken":"top-secret","ok":1} ?invite=xyz"#);
        assert!(!detail.contains("top-secret"));
        assert!(!detail.contains("xyz"));
        assert!(detail.contains("\"ok\":1"));
    }

    #[test]
    fn redacts_invite_urls_but_keeps_public_urls() {
        let invite = sanitize_detail("join https://abc.opentunnel.xyz/#invite=SECRET value");
        assert!(!invite.contains("SECRET"));
        assert!(!invite.contains("abc.opentunnel.xyz"));
        assert!(invite.contains("[redacted-url]"));

        let public = sanitize_detail("see https://example.com/docs for help");
        assert!(public.contains("https://example.com/docs"));
    }

    #[test]
    fn strips_control_characters_and_truncates() {
        let long = format!("token=SECRET {}", "x".repeat(4000));
        let detail = sanitize_detail(&format!("line1\nline2\r\n\x00 {long}"));
        assert!(!detail.contains("SECRET"));
        assert!(!detail.chars().any(char::is_control));
        assert!(detail.chars().count() <= MAX_DETAIL_CHARS);
        assert!(detail.ends_with("..."));
    }

    #[test]
    fn process_failed_is_bounded_and_redacted() {
        let error =
            TunnelError::process_failed("opentunnel", Some(2), "boom token=SECRET\nsecond line");
        let message = error.to_string();
        assert!(!message.contains("SECRET"));
        assert!(!message.contains('\n'));
        match error {
            TunnelError::ProcessFailed { stderr, .. } => {
                assert!(stderr.chars().count() <= MAX_DETAIL_CHARS);
                assert!(!stderr.contains("SECRET"));
            }
            other => panic!("unexpected variant: {other}"),
        }
    }
}
