//! Pinned, app-owned toolchain manifest.
//!
//! The manifest is the single source of truth for which artifact may be downloaded and which
//! SHA-256 it must have. It is intentionally data-only; release signing of the manifest itself
//! is tracked separately in gate G5.

use std::collections::BTreeSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::ToolchainError;

/// Supported manifest schema version.
pub const MANIFEST_SCHEMA_VERSION: u32 = 1;

/// Release channel a component version comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    /// Official stable release channel.
    Stable,
    /// Official nightly release channel (default for yt-dlp).
    Nightly,
    /// Explicitly pinned build.
    Pinned,
}

/// Artifact container format.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchiveKind {
    /// Downloaded file is itself the single executable.
    Raw,
    /// ZIP archive.
    Zip,
    /// XZ-compressed TAR archive.
    TarXz,
}

/// One executable provided by an artifact.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BinarySpec {
    /// Logical binary name exposed to the app (e.g. `yt-dlp`, `deno`, `ffmpeg`).
    pub name: String,
    /// Path of the binary inside the artifact (ignored for `raw` except for validation).
    pub path: String,
    /// Arguments passed to the binary for the install smoke test (e.g. `["--version"]`).
    pub smoke_args: Vec<String>,
}

/// Platform-specific downloadable artifact.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactManifest {
    /// Target triple (e.g. `aarch64-unknown-linux-gnu`).
    pub target: String,
    /// HTTPS URL of the artifact.
    pub url: String,
    /// Pinned lowercase SHA-256 (64 hex characters).
    pub sha256: String,
    /// Container format.
    pub archive: ArchiveKind,
    /// Executables provided by the artifact.
    pub binaries: Vec<BinarySpec>,
}

/// A tool and the artifacts available for it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComponentManifest {
    /// Component identifier (`yt-dlp`, `deno`, `ffmpeg`, ...).
    pub id: String,
    /// Pinned version string.
    pub version: String,
    /// Release channel.
    pub channel: Channel,
    /// License expression or notice summary.
    pub license: String,
    /// Upstream project or release page URL.
    pub source_url: String,
    /// Platform artifacts.
    pub artifacts: Vec<ArtifactManifest>,
}

impl ComponentManifest {
    /// Returns the artifact matching `target`, if declared.
    #[must_use]
    pub fn artifact_for_target(&self, target: &str) -> Option<&ArtifactManifest> {
        self.artifacts
            .iter()
            .find(|artifact| artifact.target == target)
    }
}

/// Pinned toolchain manifest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolchainManifest {
    /// Manifest schema version (must be [`MANIFEST_SCHEMA_VERSION`]).
    pub schema_version: u32,
    /// Declared components.
    pub components: Vec<ComponentManifest>,
}

impl ToolchainManifest {
    /// Parses and validates a manifest from JSON text.
    pub fn from_json_str(json: &str) -> Result<Self, ToolchainError> {
        let manifest: Self = serde_json::from_str(json)
            .map_err(|error| ToolchainError::InvalidManifest(error.to_string()))?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// Loads and validates a manifest from a JSON file.
    pub fn from_path(path: impl AsRef<Path>) -> Result<Self, ToolchainError> {
        let text = std::fs::read_to_string(path)?;
        Self::from_json_str(&text)
    }

    /// Validates structural invariants of the manifest.
    pub fn validate(&self) -> Result<(), ToolchainError> {
        if self.schema_version != MANIFEST_SCHEMA_VERSION {
            return Err(ToolchainError::InvalidManifest(format!(
                "unsupported schema_version {} (expected {MANIFEST_SCHEMA_VERSION})",
                self.schema_version
            )));
        }
        if self.components.is_empty() {
            return Err(ToolchainError::InvalidManifest(
                "manifest must declare at least one component".to_owned(),
            ));
        }

        let mut component_ids = BTreeSet::new();
        for component in &self.components {
            if component.id.trim().is_empty() {
                return Err(ToolchainError::InvalidManifest(
                    "component id must not be empty".to_owned(),
                ));
            }
            if !component_ids.insert(component.id.as_str()) {
                return Err(ToolchainError::InvalidManifest(format!(
                    "duplicate component id: {}",
                    component.id
                )));
            }
            if component.version.trim().is_empty() {
                return Err(ToolchainError::InvalidManifest(format!(
                    "component {} has an empty version",
                    component.id
                )));
            }
            if component.license.trim().is_empty() {
                return Err(ToolchainError::InvalidManifest(format!(
                    "component {} has an empty license",
                    component.id
                )));
            }
            validate_https_url(&component.source_url, "source_url")?;
            if component.artifacts.is_empty() {
                return Err(ToolchainError::InvalidManifest(format!(
                    "component {} declares no artifacts",
                    component.id
                )));
            }

            let mut targets = BTreeSet::new();
            for artifact in &component.artifacts {
                if artifact.target.trim().is_empty() {
                    return Err(ToolchainError::InvalidManifest(format!(
                        "component {} has an artifact with an empty target",
                        component.id
                    )));
                }
                if !targets.insert(artifact.target.as_str()) {
                    return Err(ToolchainError::InvalidManifest(format!(
                        "component {} has duplicate artifact target {}",
                        component.id, artifact.target
                    )));
                }
                validate_https_url(&artifact.url, "artifact url")?;
                validate_sha256(&artifact.sha256)?;
                validate_binaries(component, artifact)?;
            }
        }
        Ok(())
    }

    /// Returns a component by id.
    #[must_use]
    pub fn component(&self, id: &str) -> Option<&ComponentManifest> {
        self.components.iter().find(|component| component.id == id)
    }
}

fn validate_https_url(value: &str, field: &str) -> Result<(), ToolchainError> {
    if !value.starts_with("https://") || value.len() <= "https://".len() {
        return Err(ToolchainError::InvalidManifest(format!(
            "{field} must be an https URL"
        )));
    }
    Ok(())
}

fn validate_sha256(value: &str) -> Result<(), ToolchainError> {
    if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(ToolchainError::InvalidManifest(
            "sha256 must be exactly 64 hexadecimal characters".to_owned(),
        ));
    }
    Ok(())
}

fn validate_binaries(
    component: &ComponentManifest,
    artifact: &ArtifactManifest,
) -> Result<(), ToolchainError> {
    if artifact.binaries.is_empty() {
        return Err(ToolchainError::InvalidManifest(format!(
            "component {} artifact {} declares no binaries",
            component.id, artifact.target
        )));
    }
    if artifact.archive == ArchiveKind::Raw && artifact.binaries.len() != 1 {
        return Err(ToolchainError::InvalidManifest(format!(
            "component {} raw artifact {} must declare exactly one binary",
            component.id, artifact.target
        )));
    }
    let mut names = BTreeSet::new();
    for binary in &artifact.binaries {
        if binary.name.trim().is_empty() {
            return Err(ToolchainError::InvalidManifest(
                "binary name must not be empty".to_owned(),
            ));
        }
        if binary.name.contains(['/', '\\']) || binary.name == "." || binary.name == ".." {
            return Err(ToolchainError::InvalidManifest(format!(
                "invalid binary name: {}",
                binary.name
            )));
        }
        if !names.insert(binary.name.as_str()) {
            return Err(ToolchainError::InvalidManifest(format!(
                "component {} has duplicate binary name {}",
                component.id, binary.name
            )));
        }
        if binary.path.trim().is_empty() || binary.path.contains("..") {
            return Err(ToolchainError::InvalidManifest(format!(
                "invalid binary path for {}",
                binary.name
            )));
        }
    }
    Ok(())
}

/// Maps the running platform to the target triple used in manifests.
#[must_use]
pub fn current_target() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "x86_64-unknown-linux-gnu",
        ("linux", "aarch64") => "aarch64-unknown-linux-gnu",
        ("macos", "x86_64") => "x86_64-apple-darwin",
        ("macos", "aarch64") => "aarch64-apple-darwin",
        ("windows", "x86_64") => "x86_64-pc-windows-msvc",
        ("windows", "aarch64") => "aarch64-pc-windows-msvc",
        _ => "unsupported",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID_SHA: &str = "f1d318d9bfeb9ca82e78112450eaceaf8ec289d1e8d363542456332d0efe54d9";

    fn manifest_json() -> String {
        format!(
            r#"{{
              "schema_version": 1,
              "components": [
                {{
                  "id": "yt-dlp",
                  "version": "2026.12.22.232701",
                  "channel": "nightly",
                  "license": "GPL-3.0-or-later",
                  "source_url": "https://github.com/yt-dlp/yt-dlp-nightly-builds/releases/tag/2026.12.22.232701",
                  "artifacts": [
                    {{
                      "target": "aarch64-unknown-linux-gnu",
                      "url": "https://example.invalid/yt-dlp",
                      "sha256": "{VALID_SHA}",
                      "archive": "raw",
                      "binaries": [
                        {{ "name": "yt-dlp", "path": "yt-dlp", "smoke_args": ["--version"] }}
                      ]
                    }}
                  ]
                }}
              ]
            }}"#
        )
    }

    #[test]
    fn valid_manifest_parses_and_finds_artifact() {
        let manifest = ToolchainManifest::from_json_str(&manifest_json()).expect("valid manifest");
        let component = manifest.component("yt-dlp").expect("component");
        let artifact = component
            .artifact_for_target("aarch64-unknown-linux-gnu")
            .expect("artifact");
        assert_eq!(artifact.archive, ArchiveKind::Raw);
        assert_eq!(component.channel, Channel::Nightly);
        assert!(
            component
                .artifact_for_target("x86_64-pc-windows-msvc")
                .is_none()
        );
        assert!(manifest.component("missing").is_none());
    }

    #[test]
    fn rejects_bad_schema_version_and_empty_components() {
        let json = manifest_json().replace("\"schema_version\": 1", "\"schema_version\": 2");
        assert!(matches!(
            ToolchainManifest::from_json_str(&json),
            Err(ToolchainError::InvalidManifest(_))
        ));
        let json = r#"{"schema_version": 1, "components": []}"#;
        assert!(matches!(
            ToolchainManifest::from_json_str(json),
            Err(ToolchainError::InvalidManifest(_))
        ));
    }

    #[test]
    fn rejects_non_https_url_and_bad_checksum() {
        let json = manifest_json().replace(
            "https://example.invalid/yt-dlp",
            "http://example.invalid/yt-dlp",
        );
        assert!(matches!(
            ToolchainManifest::from_json_str(&json),
            Err(ToolchainError::InvalidManifest(_))
        ));
        let json = manifest_json().replace(VALID_SHA, "abc123");
        assert!(matches!(
            ToolchainManifest::from_json_str(&json),
            Err(ToolchainError::InvalidManifest(_))
        ));
        let short_https = manifest_json().replace("https://example.invalid/yt-dlp", "https://");
        assert!(matches!(
            ToolchainManifest::from_json_str(&short_https),
            Err(ToolchainError::InvalidManifest(_))
        ));
    }

    #[test]
    fn raw_artifact_requires_exactly_one_binary_and_unique_names() {
        let mut manifest = ToolchainManifest::from_json_str(&manifest_json()).unwrap();
        manifest.components[0].artifacts[0].binaries.clear();
        assert!(matches!(
            manifest.validate(),
            Err(ToolchainError::InvalidManifest(_))
        ));

        let mut manifest = ToolchainManifest::from_json_str(&manifest_json()).unwrap();
        manifest.components[0].artifacts[0].archive = ArchiveKind::Zip;
        let duplicate = BinarySpec {
            name: "a".to_owned(),
            path: "a".to_owned(),
            smoke_args: Vec::new(),
        };
        manifest.components[0].artifacts[0].binaries = vec![
            duplicate.clone(),
            BinarySpec {
                name: "a".to_owned(),
                path: "b".to_owned(),
                ..duplicate
            },
        ];
        assert!(matches!(
            manifest.validate(),
            Err(ToolchainError::InvalidManifest(_))
        ));

        let mut manifest = ToolchainManifest::from_json_str(&manifest_json()).unwrap();
        manifest.components[0].artifacts[0]
            .binaries
            .push(BinarySpec {
                name: "second".to_owned(),
                path: "second".to_owned(),
                smoke_args: Vec::new(),
            });
        assert!(matches!(
            manifest.validate(),
            Err(ToolchainError::InvalidManifest(_))
        ));
    }

    #[test]
    fn rejects_duplicate_component_and_target() {
        let json = manifest_json();
        let manifest = ToolchainManifest::from_json_str(&json).unwrap();
        let duplicate = ToolchainManifest {
            components: vec![
                manifest.components[0].clone(),
                manifest.components[0].clone(),
            ],
            ..manifest.clone()
        };
        assert!(matches!(
            duplicate.validate(),
            Err(ToolchainError::InvalidManifest(_))
        ));

        let mut duplicate_target = manifest;
        let mut second = duplicate_target.components[0].artifacts[0].clone();
        second.url = "https://example.invalid/other".to_owned();
        duplicate_target.components[0].artifacts.push(second);
        assert!(matches!(
            duplicate_target.validate(),
            Err(ToolchainError::InvalidManifest(_))
        ));
    }

    #[test]
    fn current_target_is_known_for_supported_platforms() {
        let target = current_target();
        assert!(
            target.ends_with("-linux-gnu")
                || target.ends_with("-apple-darwin")
                || target.ends_with("-windows-msvc")
                || target == "unsupported"
        );
    }
}
