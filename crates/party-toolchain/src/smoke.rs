//! Smoke-test abstraction and process-based implementation.

use std::path::Path;
use std::process::{Command, Stdio};

use crate::error::ToolchainError;

/// Verifies that a freshly staged binary can run in the target environment.
pub trait SmokeTester {
    /// Runs the binary with the declared smoke arguments and returns a short version summary.
    fn check(&self, binary: &Path, args: &[String]) -> Result<String, ToolchainError>;
}

/// Runs `<binary> <args...>` and requires a zero exit status.
#[derive(Clone, Copy, Debug, Default)]
pub struct ProcessSmokeTester;

impl SmokeTester for ProcessSmokeTester {
    fn check(&self, binary: &Path, args: &[String]) -> Result<String, ToolchainError> {
        let display = binary.display().to_string();
        let output = Command::new(binary)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| ToolchainError::SmokeTestFailed {
                binary: display.clone(),
                reason: error.to_string(),
            })?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let detail = stderr.trim();
            let reason = if detail.is_empty() {
                format!("exit status {}", output.status)
            } else {
                format!("exit status {}: {detail}", output.status)
            };
            return Err(ToolchainError::SmokeTestFailed {
                binary: display,
                reason,
            });
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        let summary = stdout.trim();
        if summary.is_empty() {
            Ok(format!("exit status {} (no stdout)", output.status))
        } else {
            Ok(summary.to_owned())
        }
    }
}
