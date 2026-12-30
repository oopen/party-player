use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use party_media::{
    HttpGet, HttpResponse, InvidiousConfig, InvidiousHealth, InvidiousProvider, MAX_QUERY_CHARS,
    MediaError, MediaProvider, SearchRequest, SearchResult,
};

const BASE: &str = "https://invidious.example";

#[derive(Debug)]
enum FakeReply {
    Ok(HttpResponse),
    Err(String),
}

#[derive(Clone, Debug, Default)]
struct FakeHttpGet {
    calls: Rc<RefCell<Vec<String>>>,
    replies: Rc<RefCell<VecDeque<FakeReply>>>,
}

impl FakeHttpGet {
    fn new() -> Self {
        Self::default()
    }

    fn with_ok(self, status: u16, body: impl Into<String>) -> Self {
        self.replies
            .borrow_mut()
            .push_back(FakeReply::Ok(HttpResponse {
                status,
                body: body.into(),
            }));
        self
    }

    fn with_transport_error(self, message: &str) -> Self {
        self.replies
            .borrow_mut()
            .push_back(FakeReply::Err(message.to_owned()));
        self
    }

    fn calls(&self) -> Vec<String> {
        self.calls.borrow().clone()
    }
}

impl HttpGet for FakeHttpGet {
    fn get(&self, url: &str) -> Result<HttpResponse, MediaError> {
        self.calls.borrow_mut().push(url.to_owned());
        let reply = self.replies.borrow_mut().pop_front();
        match reply {
            Some(FakeReply::Ok(response)) => Ok(response),
            Some(FakeReply::Err(message)) => Err(MediaError::Transport(message)),
            None => Err(MediaError::Transport("no fake response queued".to_owned())),
        }
    }
}

fn provider(base_url: &str, http: FakeHttpGet) -> InvidiousProvider<FakeHttpGet> {
    InvidiousProvider::with_http(InvidiousConfig::new(base_url), http)
        .expect("test configuration should be valid")
}

fn search(
    provider: &InvidiousProvider<FakeHttpGet>,
    query: &str,
    limit: usize,
) -> Result<Vec<SearchResult>, MediaError> {
    provider.search(SearchRequest::new(query, limit))
}

fn video(video_id: &str, title: &str, author: &str, length: u64) -> String {
    format!(
        r#"{{"type":"video","videoId":"{video_id}","title":"{title}","author":"{author}","lengthSeconds":{length}}}"#
    )
}

#[test]
fn search_builds_percent_encoded_url_for_normalized_base() {
    let http = FakeHttpGet::new().with_ok(200, "[]");
    let provider = provider("https://invidious.example/inv/", http.clone());

    let results = search(&provider, "a b&c=d/é?", 7).expect("search should succeed");
    assert!(results.is_empty());
    assert_eq!(provider.base_url(), "https://invidious.example/inv");
    assert_eq!(
        http.calls(),
        vec![
            "https://invidious.example/inv/api/v1/search?q=a%20b%26c%3Dd%2F%C3%A9%3F&type=video&page=1"
                .to_owned()
        ]
    );
}

#[test]
fn search_encoding_keeps_unreserved_characters_and_unicode_bytes() {
    let http = FakeHttpGet::new().with_ok(200, "[]");
    let provider = provider(BASE, http.clone());

    let results = search(&provider, "  Toto - Africa (1982) ~_./ 日本語  ", 5)
        .expect("search should succeed");
    assert!(results.is_empty());
    assert_eq!(
        http.calls(),
        vec![
            "https://invidious.example/api/v1/search?q=Toto%20-%20Africa%20%281982%29%20~_.%2F%20%E6%97%A5%E6%9C%AC%E8%AA%9E&type=video&page=1"
                .to_owned()
        ]
    );
}

#[test]
fn search_parses_video_entries_and_filters_other_types() {
    let body = r#"[
        {"type":"video","videoId":"vid1","title":"First Video","author":"Artist One","lengthSeconds":180},
        {"type":"channel","authorId":"ch1","author":"Some Channel","title":"Channel"},
        {"type":"playlist","playlistId":"pl1","title":"A Playlist","author":"Someone"},
        null,
        42,
        "text",
        {"type":"video","videoId":"vid2","title":"Second Video","author":"Artist Two","lengthSeconds":61.5},
        {"type":"video","videoId":"vid3","title":"No Author","lengthSeconds":"bad"},
        {"type":"video","videoId":"missing-title"},
        {"type":"video","title":"Missing Id","author":"Nobody"},
        {"type":"video","videoId":"   ","title":"Blank Id"},
        {"videoId":"no-type","title":"Missing Type"},
        {"type":"video","videoId":"vid4","title":"Live Stream","author":null,"lengthSeconds":null}
    ]"#;
    let http = FakeHttpGet::new().with_ok(200, body);
    let provider = provider(BASE, http);

    let results = search(&provider, "music", 10).expect("search should succeed");

    assert_eq!(
        results,
        vec![
            SearchResult {
                provider: "invidious".to_owned(),
                source_id: "vid1".to_owned(),
                title: "First Video".to_owned(),
                author: Some("Artist One".to_owned()),
                duration_secs: Some(180),
                url: None,
                thumbnail_url: None,
                artist: Some("Artist One".to_owned()),
                album: None,
                album_artist: None,
                track_number: None,
                year: None,
                quality_hint: None,
            },
            SearchResult {
                provider: "invidious".to_owned(),
                source_id: "vid2".to_owned(),
                title: "Second Video".to_owned(),
                author: Some("Artist Two".to_owned()),
                duration_secs: Some(62),
                url: None,
                thumbnail_url: None,
                artist: Some("Artist Two".to_owned()),
                album: None,
                album_artist: None,
                track_number: None,
                year: None,
                quality_hint: None,
            },
            SearchResult {
                provider: "invidious".to_owned(),
                source_id: "vid3".to_owned(),
                title: "No Author".to_owned(),
                author: None,
                duration_secs: None,
                url: None,
                thumbnail_url: None,
                artist: None,
                album: None,
                album_artist: None,
                track_number: None,
                year: None,
                quality_hint: None,
            },
            SearchResult {
                provider: "invidious".to_owned(),
                source_id: "vid4".to_owned(),
                title: "Live Stream".to_owned(),
                author: None,
                duration_secs: None,
                url: None,
                thumbnail_url: None,
                artist: None,
                album: None,
                album_artist: None,
                track_number: None,
                year: None,
                quality_hint: None,
            },
        ]
    );
    assert_eq!(provider.name(), "invidious");
}

#[test]
fn search_clamps_limit_and_truncates_results() {
    let body = format!(
        "[{},{},{}]",
        video("v1", "One", "A", 10),
        video("v2", "Two", "B", 20),
        video("v3", "Three", "C", 30)
    );
    let http = FakeHttpGet::new()
        .with_ok(200, body.as_str())
        .with_ok(200, body.as_str())
        .with_ok(200, body.as_str());
    let provider = provider(BASE, http);

    let zero = search(&provider, "one", 0).expect("zero limit clamps to one");
    assert_eq!(zero.len(), 1);
    assert_eq!(zero[0].source_id, "v1");

    let two = search(&provider, "one", 2).expect("limit within range");
    assert_eq!(
        two.iter()
            .map(|result| result.source_id.as_str())
            .collect::<Vec<_>>(),
        vec!["v1", "v2"]
    );

    let high = search(&provider, "one", 500).expect("high limit clamps to twenty");
    assert_eq!(high.len(), 3);
}

#[test]
fn search_non_200_maps_to_upstream_with_bounded_body_excerpt() {
    let http = FakeHttpGet::new()
        .with_ok(503, "maintenance in progress")
        .with_ok(500, format!("ERROR {}", "z".repeat(1000)));
    let provider = provider(BASE, http);

    let error = search(&provider, "music", 5).expect_err("503 must fail");
    let MediaError::Upstream(message) = error else {
        panic!("expected Upstream, got {error:?}");
    };
    assert!(message.contains("503"));
    assert!(message.contains("maintenance in progress"));

    let error = search(&provider, "music", 5).expect_err("500 must fail");
    let MediaError::Upstream(message) = error else {
        panic!("expected Upstream, got {error:?}");
    };
    assert!(message.contains("500"));
    assert!(message.ends_with("..."));
    assert!(
        message.chars().count() < 300,
        "message should be bounded, got {} chars",
        message.chars().count()
    );
}

#[test]
fn search_malformed_json_maps_to_parse() {
    let http = FakeHttpGet::new()
        .with_ok(200, "<html>not json</html>")
        .with_ok(200, r#"{"error":"Something went wrong"}"#);
    let provider = provider(BASE, http);

    let error = search(&provider, "music", 5).expect_err("invalid JSON must fail");
    assert!(
        matches!(error, MediaError::Parse(_)),
        "unexpected error: {error:?}"
    );

    let error = search(&provider, "music", 5).expect_err("non-array JSON must fail");
    assert!(
        matches!(error, MediaError::Parse(_)),
        "unexpected error: {error:?}"
    );
}

#[test]
fn search_rejects_invalid_queries_without_http_call() {
    let http = FakeHttpGet::new();
    let provider = provider(BASE, http.clone());
    let too_long = "a".repeat(MAX_QUERY_CHARS + 1);

    for query in ["", "   ", "\t\n", "bad\u{0000}query", "line\nbreak"] {
        let error = search(&provider, query, 5).expect_err("invalid query must fail");
        assert!(
            matches!(error, MediaError::InvalidQuery(_)),
            "unexpected error for {query:?}: {error:?}"
        );
    }
    let error = search(&provider, &too_long, 5).expect_err("too long query must fail");
    assert!(matches!(error, MediaError::InvalidQuery(_)));
    assert!(http.calls().is_empty());
}

#[test]
fn search_propagates_transport_errors() {
    let http = FakeHttpGet::new().with_transport_error("dns failure");

    let error = search(&provider(BASE, http), "music", 5).expect_err("failure must propagate");
    assert_eq!(error, MediaError::Transport("dns failure".to_owned()));
}

#[test]
fn health_parses_version_and_software_from_stats_endpoint() {
    let http = FakeHttpGet::new().with_ok(
        200,
        r#"{"version":"2.1.0","software":{"name":"invidious","version":"2.1.0","branch":"master"},"openRegistrations":false}"#,
    );
    let provider = provider("https://invidious.example/inv/", http.clone());

    let health = provider.health().expect("health should succeed");
    assert_eq!(
        health,
        InvidiousHealth {
            version: Some("2.1.0".to_owned()),
            software: Some("invidious".to_owned()),
        }
    );
    assert_eq!(
        http.calls(),
        vec!["https://invidious.example/inv/api/v1/stats".to_owned()]
    );
}

#[test]
fn health_falls_back_to_software_version_and_string_software() {
    let http = FakeHttpGet::new()
        .with_ok(
            200,
            r#"{"software":{"name":"invidious","version":"2.0.0"}}"#,
        )
        .with_ok(200, r#"{"software":"invidious-companion"}"#);
    let provider = provider(BASE, http);

    let first = provider.health().expect("nested version fallback");
    assert_eq!(
        first,
        InvidiousHealth {
            version: Some("2.0.0".to_owned()),
            software: Some("invidious".to_owned()),
        }
    );

    let second = provider.health().expect("string software accepted");
    assert_eq!(
        second,
        InvidiousHealth {
            version: None,
            software: Some("invidious-companion".to_owned()),
        }
    );
}

#[test]
fn health_maps_http_parse_and_transport_errors() {
    let http = FakeHttpGet::new()
        .with_ok(503, "starting up")
        .with_ok(200, "not json")
        .with_ok(200, "{}")
        .with_transport_error("connection refused");
    let provider = provider(BASE, http);

    let error = provider.health().expect_err("503 must fail");
    assert!(
        matches!(&error, MediaError::Upstream(message) if message.contains("503")),
        "unexpected error: {error:?}"
    );

    let error = provider.health().expect_err("invalid JSON must fail");
    assert!(
        matches!(error, MediaError::Parse(_)),
        "unexpected error: {error:?}"
    );

    let error = provider.health().expect_err("empty object must fail");
    assert!(
        matches!(error, MediaError::Parse(_)),
        "unexpected error: {error:?}"
    );

    let error = provider
        .health()
        .expect_err("transport failure must propagate");
    assert_eq!(
        error,
        MediaError::Transport("connection refused".to_owned())
    );
}

#[test]
fn base_url_validation_accepts_https_and_http_loopback_and_normalizes_slashes() {
    let cases = [
        ("https://invidious.example", "https://invidious.example"),
        ("https://invidious.example/", "https://invidious.example"),
        (
            "https://invidious.example/inv/",
            "https://invidious.example/inv",
        ),
        (
            "https://invidious.example/inv///",
            "https://invidious.example/inv",
        ),
        (
            "https://invidious.example:8443/",
            "https://invidious.example:8443",
        ),
        (
            "  https://invidious.example/  ",
            "https://invidious.example",
        ),
        ("HTTPS://invidious.example/", "https://invidious.example"),
        ("http://localhost:3000/", "http://localhost:3000"),
        ("http://LOCALHOST:3000", "http://LOCALHOST:3000"),
        ("http://127.0.0.1:3000/", "http://127.0.0.1:3000"),
        ("http://[::1]:3000/", "http://[::1]:3000"),
        ("https://[::1]/", "https://[::1]"),
        (
            "https://[2001:db8::1]:8443/inv/",
            "https://[2001:db8::1]:8443/inv",
        ),
    ];
    for (input, expected) in cases {
        let http = FakeHttpGet::new();
        let provider = match InvidiousProvider::with_http(InvidiousConfig::new(input), http.clone())
        {
            Ok(provider) => provider,
            Err(error) => panic!("expected {input:?} to be accepted, got {error:?}"),
        };
        assert_eq!(provider.base_url(), expected, "input {input:?}");
        assert!(http.calls().is_empty());
    }
}

#[test]
fn base_url_validation_rejects_unsafe_or_malformed_urls() {
    let invalid = [
        "",
        "   ",
        "invidious.example",
        "ftp://invidious.example",
        "file:///etc/passwd",
        "http://invidious.example",
        "http://localhost.evil.example",
        "http://127.0.0.2",
        "https://user:pass@invidious.example",
        "https://user@invidious.example",
        "https://invidious.example/?foo=bar",
        "https://invidious.example/#fragment",
        "https://invidious.example/path?x=1",
        "https://invidious.example/path#frag",
        "https://",
        "https://:3000",
        "https://invidious.example:0",
        "https://invidious.example:65536",
        "https://invidious.example:notaport",
        "https://invidious.example:80:90",
        "https://[::1",
        "https://[not-ipv6]/",
        "https://invid[::1]/",
        "https://invidious.example/pa th",
        "https://invidious.example/a\\b",
        "https://exa_mple.example",
    ];
    for input in invalid {
        let http = FakeHttpGet::new();
        let result = InvidiousProvider::with_http(InvidiousConfig::new(input), http.clone());
        let error = match result {
            Ok(_) => panic!("expected {input:?} to be rejected"),
            Err(error) => error,
        };
        assert!(
            matches!(error, MediaError::InvalidConfig(_)),
            "input {input:?}: {error:?}"
        );
        assert!(http.calls().is_empty());
    }
}

#[test]
fn config_validates_timeout_and_production_constructor_normalizes_base_url() {
    let provider = InvidiousProvider::new(InvidiousConfig::new("https://invidious.example/"))
        .expect("valid configuration should build without network access");
    assert_eq!(provider.base_url(), "https://invidious.example");

    let invalid_timeout = InvidiousConfig::new(BASE).with_timeout_secs(0);
    let error = InvidiousProvider::with_http(invalid_timeout, FakeHttpGet::new())
        .expect_err("zero timeout must be rejected");
    assert!(
        matches!(error, MediaError::InvalidConfig(_)),
        "unexpected error: {error:?}"
    );

    let error = InvidiousProvider::new(InvidiousConfig::new("http://invidious.example"))
        .expect_err("non-loopback http must be rejected");
    assert!(
        matches!(error, MediaError::InvalidConfig(_)),
        "unexpected error: {error:?}"
    );

    let config = InvidiousConfig {
        base_url: BASE.to_owned(),
        ..InvidiousConfig::default().with_timeout_secs(5)
    };
    assert_eq!(config.timeout_secs, Some(5));
    let provider = InvidiousProvider::new(config).expect("explicit timeout configuration accepted");
    assert_eq!(provider.base_url(), BASE);
}
