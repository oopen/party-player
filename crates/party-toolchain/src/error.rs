//! Error type for the managed media toolchain.

use thiserror::Error;

/// Errors returned by manifest, state, download, verification and install operations.
#[derive(Debug, Error)]
pub enum ToolchainError {
    /// Filesystem failure.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// Manifest is structurally invalid.
    #[error("invalid manifest: {0}")]
    InvalidManifest(String),

    /// Requested component is not present in the manifest or state.
    #[error("unknown component: {0}")]
    UnknownComponent(String),

    /// Manifest has no artifact for the running target triple.
    #[error("no artifact for component {component} and target {target}")]
    NoArtifactForTarget {
        /// Component identifier.
        component: String,
        /// Target triple.
        target: String,
    },

    /// A component is not installed yet.
    #[error("component is not installed: {0}")]
    ComponentNotInstalled(String),

    /// A logical binary is not provided by the installed component.
    #[error("binary {binary} is not provided by component {component}")]
    BinaryNotInstalled {
        /// Component identifier.
        component: String,
        /// Logical binary name.
        binary: String,
    },

    /// Updates are frozen for the current party.
    #[error("updates are frozen for the current party")]
    UpdatesFrozen,

    /// Network download failed.
    #[error("download failed: {0}")]
    Download(String),

    /// Downloaded artifact does not match its pinned SHA-256.
    #[error("checksum mismatch: expected {expected}, got {actual}")]
    ChecksumMismatch {
        /// Pinned checksum.
        expected: String,
        /// Actual checksum.
        actual: String,
    },

    /// Archive extraction failed.
    #[error("archive error: {0}")]
    Archive(String),

    /// A declared binary was not found in the extracted archive.
    #[error("declared binary not found in artifact: {0}")]
    MissingBinary(String),

    /// Archive contains an unsafe entry (traversal, absolute path, link, special file).
    #[error("unsafe archive entry: {0}")]
    UnsafeArchiveEntry(String),

    /// Smoke test failed; the candidate is never activated.
    #[error("smoke test failed for {binary}: {reason}")]
    SmokeTestFailed {
        /// Logical binary name or path.
        binary: String,
        /// Failure detail.
        reason: String,
    },

    /// Rollback requested without a previous version.
    #[error("no previous version to roll back to for component: {0}")]
    NoPreviousVersion(String),

    /// Persisted state is invalid or missing required data.
    #[error("state error: {0}")]
    State(String),

    /// Running a managed binary failed.
    #[error("process error: {0}")]
    Process(String),
}
