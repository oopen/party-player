//! `yt-dlp` search provider backed by an injectable command runner.
//!
//! The provider never invokes a shell. It builds an argument vector, runs the configured binary
//! through a [`CommandRunner`] and parses `yt-dlp --dump-json` JSON-lines output into
//! [`SearchResult`] values. Queries are validated and never interpreted as options because they
//! are always embedded in the `ytsearch<limit>:<query>` pseudo-URL.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

use crate::provider::{
    MediaError, MediaProvider, SearchRequest, SearchResult, bounded_excerpt, clamp_limit,
    non_empty_str, normalize_query, value_to_u64,
};

/// Stable provider identifier used in [`SearchResult::provider`].
pub const PROVIDER_NAME: &str = "yt-dlp";

/// Flags always passed to `yt-dlp` for flat metadata searches.
const BASE_ARGS: [&str; 4] = [
    "--flat-playlist",
    "--dump-json",
    "--no-warnings",
    "--ignore-config",
];

/// Maximum number of stderr characters included in an [`MediaError::Upstream`] message.
const MAX_STDERR_EXCERPT_CHARS: usize = 300;

/// Captured result of running an external command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandOutput {
    /// Whether the command exited with a zero status.
    pub success: bool,
    /// Process exit code, or `None` when the process was terminated by a signal.
    pub exit_code: Option<i32>,
    /// Captured standard output decoded lossily as UTF-8.
    pub stdout: String,
    /// Captured standard error decoded lossily as UTF-8.
    pub stderr: String,
}

impl CommandOutput {
    /// Builds a successful output with the given stdout and empty stderr.
    #[must_use]
    pub fn success(stdout: impl Into<String>) -> Self {
        Self {
            success: true,
            exit_code: Some(0),
            stdout: stdout.into(),
            stderr: String::new(),
        }
    }

    /// Builds a failed output with the given exit code and stderr, and empty stdout.
    #[must_use]
    pub fn failure(exit_code: i32, stderr: impl Into<String>) -> Self {
        Self {
            success: false,
            exit_code: Some(exit_code),
            stdout: String::new(),
            stderr: stderr.into(),
        }
    }
}

/// Runs an external program with explicit arguments and captures its output.
pub trait CommandRunner {
    /// Runs `program` with `args` and returns its captured output.
    ///
    /// Transport-level failures (for example a missing binary) are reported as
    /// [`MediaError::ProviderUnavailable`]; non-zero exit statuses are returned as a normal
    /// [`CommandOutput`] so the provider can decide how to map them.
    fn run(&self, program: &Path, args: &[String]) -> Result<CommandOutput, MediaError>;
}

/// Production [`CommandRunner`] backed by [`std::process::Command`].
///
/// The child process is spawned directly (no shell), receives a null stdin and has stdout and
/// stderr captured.
#[derive(Clone, Copy, Debug, Default)]
pub struct ProcessRunner;

impl CommandRunner for ProcessRunner {
    fn run(&self, program: &Path, args: &[String]) -> Result<CommandOutput, MediaError> {
        let output = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .map_err(|error| {
                MediaError::ProviderUnavailable(format!(
                    "failed to run {}: {error}",
                    program.display()
                ))
            })?;
        Ok(CommandOutput {
            success: output.status.success(),
            exit_code: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

/// Search provider that queries YouTube (and other extractors) through `yt-dlp`.
#[derive(Clone, Debug)]
pub struct YtDlpProvider<R = ProcessRunner> {
    binary_path: PathBuf,
    runner: R,
    extra_args: Vec<String>,
}

impl YtDlpProvider<ProcessRunner> {
    /// Creates a provider that runs `binary_path` through [`ProcessRunner`].
    #[must_use]
    pub fn new(binary_path: impl Into<PathBuf>) -> Self {
        Self::with_runner(binary_path, ProcessRunner)
    }
}

impl<R: CommandRunner> YtDlpProvider<R> {
    /// Creates a provider with a custom runner and no extra arguments.
    #[must_use]
    pub fn with_runner(binary_path: impl Into<PathBuf>, runner: R) -> Self {
        Self {
            binary_path: binary_path.into(),
            runner,
            extra_args: Vec::new(),
        }
    }

    /// Replaces the extra arguments appended after the mandatory flags (for example
    /// `["--js-runtimes", "deno"]`).
    #[must_use]
    pub fn with_extra_args(
        mut self,
        extra_args: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        self.extra_args = extra_args.into_iter().map(Into::into).collect();
        self
    }

    /// Path of the `yt-dlp` binary that will be executed.
    #[must_use]
    pub fn binary_path(&self) -> &Path {
        &self.binary_path
    }

    /// Extra arguments appended after the mandatory flags.
    #[must_use]
    pub fn extra_args(&self) -> &[String] {
        &self.extra_args
    }

    /// Borrows the underlying command runner.
    #[must_use]
    pub fn runner(&self) -> &R {
        &self.runner
    }

    fn build_args(&self, query: &str, limit: usize) -> Vec<String> {
        let mut args = Vec::with_capacity(BASE_ARGS.len() + self.extra_args.len() + 1);
        args.extend(BASE_ARGS.iter().map(|arg| (*arg).to_owned()));
        args.extend(self.extra_args.iter().cloned());
        args.push(format!("ytsearch{limit}:{query}"));
        args
    }
}

impl<R: CommandRunner> MediaProvider for YtDlpProvider<R> {
    fn name(&self) -> &'static str {
        PROVIDER_NAME
    }

    fn search(&self, request: SearchRequest) -> Result<Vec<SearchResult>, MediaError> {
        let query = normalize_query(&request.query)?;
        let limit = clamp_limit(request.limit);
        let args = self.build_args(&query, limit);
        let output = self.runner.run(&self.binary_path, &args)?;
        if !output.success {
            return Err(MediaError::Upstream(upstream_failure_message(&output)));
        }
        Ok(parse_json_lines(&output.stdout, limit))
    }
}

/// Formats a bounded error message from a failed command output.
fn upstream_failure_message(output: &CommandOutput) -> String {
    let status = match output.exit_code {
        Some(code) => format!("exit code {code}"),
        None => "termination by signal".to_owned(),
    };
    let excerpt = bounded_excerpt(&output.stderr, MAX_STDERR_EXCERPT_CHARS);
    if excerpt.is_empty() {
        format!("{PROVIDER_NAME} failed with {status}")
    } else {
        format!("{PROVIDER_NAME} failed with {status}: {excerpt}")
    }
}

/// Parses `yt-dlp --dump-json` JSON-lines output in stdout order.
///
/// Empty lines, non-JSON lines (for example warnings printed to stdout), non-object JSON values
/// and objects missing a non-empty string `id` or `title` are skipped. At most `limit` results
/// are collected, preserving the deterministic output order.
fn parse_json_lines(stdout: &str, limit: usize) -> Vec<SearchResult> {
    let mut results = Vec::new();
    for line in stdout.lines() {
        if results.len() >= limit {
            break;
        }
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some(object) = value.as_object() else {
            continue;
        };
        let Some(source_id) = non_empty_str(object.get("id")) else {
            continue;
        };
        let Some(title) = non_empty_str(object.get("title")) else {
            continue;
        };
        let author = non_empty_str(object.get("channel"))
            .or_else(|| non_empty_str(object.get("uploader")))
            .map(str::to_owned);
        let duration_secs = object.get("duration").and_then(value_to_u64);
        let url = non_empty_str(object.get("webpage_url")).map(str::to_owned);
        results.push(SearchResult {
            provider: PROVIDER_NAME.to_owned(),
            source_id: source_id.to_owned(),
            title: title.to_owned(),
            artist: author.clone(),
            author,
            duration_secs,
            url,
            thumbnail_url: None,
            album: None,
            album_artist: None,
            track_number: None,
            year: None,
            quality_hint: None,
        });
    }
    results
}
