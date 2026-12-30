use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use party_media::{
    CommandOutput, CommandRunner, MAX_QUERY_CHARS, MediaError, MediaProvider, ProcessRunner,
    SearchRequest, SearchResult, YtDlpProvider,
};

const BINARY: &str = "/opt/party-player/toolchain/yt-dlp";

type RecordedCall = (PathBuf, Vec<String>);
type RecordedCalls = Rc<RefCell<Vec<RecordedCall>>>;

#[derive(Clone)]
struct FakeRunner {
    calls: RecordedCalls,
    result: Rc<RefCell<Option<Result<CommandOutput, MediaError>>>>,
}

impl FakeRunner {
    fn returning(result: Result<CommandOutput, MediaError>) -> Self {
        Self {
            calls: Rc::new(RefCell::new(Vec::new())),
            result: Rc::new(RefCell::new(Some(result))),
        }
    }

    fn stdout(stdout: &str) -> Self {
        Self::returning(Ok(CommandOutput::success(stdout)))
    }

    fn calls(&self) -> Vec<RecordedCall> {
        self.calls.borrow().clone()
    }
}

impl CommandRunner for FakeRunner {
    fn run(&self, program: &Path, args: &[String]) -> Result<CommandOutput, MediaError> {
        self.calls
            .borrow_mut()
            .push((program.to_path_buf(), args.to_vec()));
        let next = self.result.borrow_mut().take();
        match next {
            Some(result) => result,
            None => Err(MediaError::ProviderUnavailable(
                "fake runner has no queued output".to_owned(),
            )),
        }
    }
}

fn provider(runner: FakeRunner) -> YtDlpProvider<FakeRunner> {
    YtDlpProvider::with_runner(BINARY, runner)
}

fn search(
    provider: &YtDlpProvider<FakeRunner>,
    query: &str,
    limit: usize,
) -> Result<Vec<SearchResult>, MediaError> {
    provider.search(SearchRequest::new(query, limit))
}

fn last_args(runner: &FakeRunner) -> Vec<String> {
    runner
        .calls()
        .pop()
        .expect("runner should have been called")
        .1
}

#[test]
fn parses_multiple_json_lines_and_maps_fields_in_order() {
    let stdout = r#"WARNING: [youtube] some noisy warning on stdout
{"id":"abc123","title":"First Song","channel":"Channel One","duration":212.6,"webpage_url":"https://www.youtube.com/watch?v=abc123"}

not json at all
{"id":"def456","title":"Second Song","uploader":"Uploader Two","duration":95}
{"id":"ghi789","title":"Third Song","channel":"Channel Three","uploader":"Ignored Uploader","webpage_url":""}
"#;
    let runner = FakeRunner::stdout(stdout);
    let provider = provider(runner.clone());

    let results = search(&provider, "daft punk", 5).expect("search should succeed");

    assert_eq!(
        results,
        vec![
            SearchResult {
                provider: "yt-dlp".to_owned(),
                source_id: "abc123".to_owned(),
                title: "First Song".to_owned(),
                author: Some("Channel One".to_owned()),
                duration_secs: Some(213),
                url: Some("https://www.youtube.com/watch?v=abc123".to_owned()),
                thumbnail_url: None,
                artist: Some("Channel One".to_owned()),
                album: None,
                album_artist: None,
                track_number: None,
                year: None,
                quality_hint: None,
            },
            SearchResult {
                provider: "yt-dlp".to_owned(),
                source_id: "def456".to_owned(),
                title: "Second Song".to_owned(),
                author: Some("Uploader Two".to_owned()),
                duration_secs: Some(95),
                url: None,
                thumbnail_url: None,
                artist: Some("Uploader Two".to_owned()),
                album: None,
                album_artist: None,
                track_number: None,
                year: None,
                quality_hint: None,
            },
            SearchResult {
                provider: "yt-dlp".to_owned(),
                source_id: "ghi789".to_owned(),
                title: "Third Song".to_owned(),
                author: Some("Channel Three".to_owned()),
                duration_secs: None,
                url: None,
                thumbnail_url: None,
                artist: Some("Channel Three".to_owned()),
                album: None,
                album_artist: None,
                track_number: None,
                year: None,
                quality_hint: None,
            },
        ]
    );
    assert_eq!(provider.name(), "yt-dlp");
    let calls = runner.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, PathBuf::from(BINARY));
    assert_eq!(
        calls[0].1,
        vec![
            "--flat-playlist",
            "--dump-json",
            "--no-warnings",
            "--ignore-config",
            "ytsearch5:daft punk",
        ]
    );
}

#[test]
fn skips_malformed_and_incomplete_entries() {
    let stdout = r#"{"id":"ok1","title":"Valid"}
{"id":"no-title","channel":"X"}
{"title":"No Id"}
{"id":42,"title":"Bad Id Type"}
{"id":"   ","title":"Blank Id"}
["not","an","object"]
123
"just a string"
{"id":"ok2","title":"Also Valid","duration":"not-a-number","webpage_url":7}
"#;
    let results =
        search(&provider(FakeRunner::stdout(stdout)), "mix", 10).expect("search should succeed");

    let ids: Vec<&str> = results
        .iter()
        .map(|result| result.source_id.as_str())
        .collect();
    assert_eq!(ids, vec!["ok1", "ok2"]);
    assert_eq!(results[0].author, None);
    assert_eq!(results[1].duration_secs, None);
    assert_eq!(results[1].url, None);
}

#[test]
fn non_zero_exit_maps_to_bounded_upstream_error() {
    let stderr = format!("ERROR: {}\nsecond line", "x".repeat(2000));
    let runner = FakeRunner::returning(Ok(CommandOutput::failure(1, stderr)));

    let error = search(&provider(runner), "anything", 3).expect_err("failure must surface");
    let MediaError::Upstream(message) = error else {
        panic!("expected Upstream, got {error:?}");
    };
    assert!(message.contains("exit code 1"));
    assert!(message.contains("ERROR: xxxx"));
    assert!(message.ends_with("..."));
    assert!(
        message.chars().count() < 380,
        "message should be bounded, got {} chars",
        message.chars().count()
    );
    assert!(!message.contains("second line"));
}

#[test]
fn non_zero_exit_without_stderr_reports_exit_code() {
    let runner = FakeRunner::returning(Ok(CommandOutput::failure(2, "   \n")));

    let error = search(&provider(runner), "anything", 3).expect_err("failure must surface");
    assert_eq!(
        error,
        MediaError::Upstream("yt-dlp failed with exit code 2".to_owned())
    );
}

#[test]
fn signal_termination_is_reported_as_upstream_error() {
    let runner = FakeRunner::returning(Ok(CommandOutput {
        success: false,
        exit_code: None,
        stdout: String::new(),
        stderr: String::new(),
    }));

    let error = search(&provider(runner), "anything", 3).expect_err("failure must surface");
    assert_eq!(
        error,
        MediaError::Upstream("yt-dlp failed with termination by signal".to_owned())
    );
}

#[test]
fn rejects_empty_and_whitespace_only_queries() {
    let runner = FakeRunner::stdout("");
    let provider = provider(runner.clone());
    for query in ["", "   ", "\t\n"] {
        let error = search(&provider, query, 5).expect_err("empty query must fail");
        assert!(
            matches!(error, MediaError::InvalidQuery(_)),
            "unexpected error for {query:?}: {error:?}"
        );
    }
    assert!(runner.calls().is_empty());
}

#[test]
fn rejects_queries_over_max_length_and_control_characters() {
    let runner = FakeRunner::stdout("");
    let provider = provider(runner.clone());

    let too_long = "é".repeat(MAX_QUERY_CHARS + 1);
    let error = search(&provider, &too_long, 5).expect_err("too long query must fail");
    assert!(matches!(error, MediaError::InvalidQuery(_)));

    for query in [
        "bad\u{0000}query",
        "line\nbreak",
        "tab\tinside",
        "bell\u{0007}",
    ] {
        let error = search(&provider, query, 5).expect_err("control characters must fail");
        assert!(
            matches!(error, MediaError::InvalidQuery(_)),
            "unexpected error for {query:?}: {error:?}"
        );
    }
    assert!(runner.calls().is_empty());
}

#[test]
fn accepts_query_at_max_length_and_trims_surrounding_whitespace() {
    let query = "a".repeat(MAX_QUERY_CHARS);
    let runner = FakeRunner::stdout("");
    let provider = provider(runner.clone());

    let results =
        search(&provider, &format!("  {query}  "), 4).expect("boundary query must be accepted");
    assert!(results.is_empty());

    let expected_target = format!("ytsearch4:{query}");
    assert_eq!(
        last_args(&runner).last().map(String::as_str),
        Some(expected_target.as_str())
    );
}

#[test]
fn clamps_limit_between_one_and_twenty_and_truncates_results() {
    let stdout = concat!(
        r#"{"id":"a","title":"A"}"#,
        "\n",
        r#"{"id":"b","title":"B"}"#,
        "\n",
        r#"{"id":"c","title":"C"}"#,
        "\n",
    );

    let runner = FakeRunner::stdout(stdout);
    let results = search(&provider(runner.clone()), "test", 0).expect("zero limit clamps to one");
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].source_id, "a");
    assert_eq!(
        last_args(&runner).last().map(String::as_str),
        Some("ytsearch1:test")
    );

    let runner = FakeRunner::stdout(stdout);
    let results = search(&provider(runner.clone()), "test", 2).expect("limit within range");
    assert_eq!(results.len(), 2);
    assert_eq!(
        last_args(&runner).last().map(String::as_str),
        Some("ytsearch2:test")
    );

    let runner = FakeRunner::stdout(stdout);
    let results = search(&provider(runner.clone()), "test", 100).expect("high limit clamps");
    assert_eq!(results.len(), 3);
    assert_eq!(
        last_args(&runner).last().map(String::as_str),
        Some("ytsearch20:test")
    );
}

#[test]
fn builds_args_with_extra_args_and_unicode_query() {
    let runner = FakeRunner::stdout("");
    let provider = YtDlpProvider::with_runner(BINARY, runner.clone()).with_extra_args([
        "--js-runtimes",
        "deno",
        "--extractor-args",
        "youtube:player_client=web",
    ]);

    assert_eq!(provider.binary_path(), Path::new(BINARY));
    assert_eq!(
        provider
            .extra_args()
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        vec![
            "--js-runtimes",
            "deno",
            "--extractor-args",
            "youtube:player_client=web",
        ]
    );
    assert!(provider.runner().calls().is_empty());

    let results =
        search(&provider, "  café 日本語  ", 3).expect("unicode query should be accepted");
    assert!(results.is_empty());
    assert_eq!(
        last_args(&runner),
        vec![
            "--flat-playlist",
            "--dump-json",
            "--no-warnings",
            "--ignore-config",
            "--js-runtimes",
            "deno",
            "--extractor-args",
            "youtube:player_client=web",
            "ytsearch3:café 日本語",
        ]
    );
}

#[test]
fn propagates_runner_errors() {
    let runner = FakeRunner::returning(Err(MediaError::ProviderUnavailable(
        "binary missing".to_owned(),
    )));

    let error =
        search(&provider(runner.clone()), "anything", 3).expect_err("runner error must propagate");
    assert_eq!(
        error,
        MediaError::ProviderUnavailable("binary missing".to_owned())
    );
    assert_eq!(runner.calls().len(), 1);
}

#[test]
fn new_uses_process_runner_and_keeps_binary_path() {
    let provider = YtDlpProvider::new(BINARY);
    assert_eq!(provider.binary_path(), Path::new(BINARY));
    assert!(provider.extra_args().is_empty());
}

#[cfg(unix)]
#[test]
fn process_runner_captures_io_and_nulls_stdin() {
    let runner = ProcessRunner;
    let sh = Path::new("/bin/sh");

    let success = runner
        .run(
            sh,
            &["-c".to_owned(), "printf out; printf err >&2".to_owned()],
        )
        .expect("sh should run");
    assert!(success.success);
    assert_eq!(success.exit_code, Some(0));
    assert_eq!(success.stdout, "out");
    assert_eq!(success.stderr, "err");

    let failure = runner
        .run(sh, &["-c".to_owned(), "printf bad >&2; exit 3".to_owned()])
        .expect("sh should run");
    assert!(!failure.success);
    assert_eq!(failure.exit_code, Some(3));
    assert_eq!(failure.stdout, "");
    assert_eq!(failure.stderr, "bad");

    let stdin = runner
        .run(
            sh,
            &[
                "-c".to_owned(),
                "if read line; then printf got; else printf eof; fi".to_owned(),
            ],
        )
        .expect("sh should run");
    assert!(stdin.success);
    assert_eq!(stdin.stdout, "eof");
}

#[test]
fn process_runner_missing_binary_is_provider_unavailable() {
    let runner = ProcessRunner;
    let error = runner
        .run(Path::new("/nonexistent/party-media/yt-dlp"), &[])
        .expect_err("missing binary must fail");
    assert!(
        matches!(error, MediaError::ProviderUnavailable(_)),
        "unexpected error: {error:?}"
    );
}
