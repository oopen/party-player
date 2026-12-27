//! `party-toolchain` — verified, versioned and rollback-safe management of the media toolchain.
//!
//! The crate downloads pinned artifacts listed in an app-owned manifest, verifies their SHA-256
//! before extraction or execution, smoke-tests binaries, installs them in versioned directories
//! and atomically switches the active version. Updates can be frozen during a party and rolled
//! back to the last known-good version.

pub mod error;
pub mod fetch;
pub mod manager;
pub mod manifest;
pub mod smoke;
pub mod state;

pub use error::ToolchainError;
pub use fetch::{Fetcher, UreqFetcher};
pub use manager::{InstallOutcome, ToolchainManager, sha256_file, verify_sha256};
pub use manifest::{
    ArchiveKind, ArtifactManifest, BinarySpec, Channel, ComponentManifest, ToolchainManifest,
    current_target,
};
pub use smoke::{ProcessSmokeTester, SmokeTester};
pub use state::{ComponentState, InstalledRef, ToolchainState};
