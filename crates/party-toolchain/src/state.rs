//! Persisted toolchain state: active and previous versions per component, update freeze flag.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::ToolchainError;

/// Supported state schema version.
pub const STATE_SCHEMA_VERSION: u32 = 1;
/// State file name inside the toolchain root.
pub const STATE_FILE_NAME: &str = "state.json";

/// A versioned, target-specific installation on disk.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledRef {
    /// Tool version (e.g. `2026.12.22.232701`).
    pub version: String,
    /// Target triple the binaries were built for.
    pub target: String,
    /// Directory relative to the toolchain root (`components/<id>/<version>/<target>`).
    pub dir: String,
    /// Logical binary name -> relative path inside `dir` (e.g. `bin/yt-dlp`).
    pub binaries: BTreeMap<String, String>,
}

impl InstalledRef {
    /// Resolves a logical binary to its absolute path under `root`.
    #[must_use]
    pub fn binary_path(&self, root: &Path, binary: &str) -> Option<PathBuf> {
        self.binaries
            .get(binary)
            .map(|relative| root.join(&self.dir).join(relative))
    }

    fn validate(&self) -> Result<(), ToolchainError> {
        if self.version.trim().is_empty() || self.target.trim().is_empty() {
            return Err(ToolchainError::State(
                "installed reference has an empty version or target".to_owned(),
            ));
        }
        validate_relative_path(&self.dir, "dir")?;
        for (name, relative) in &self.binaries {
            if name.trim().is_empty() {
                return Err(ToolchainError::State(
                    "installed reference has an empty binary name".to_owned(),
                ));
            }
            validate_relative_path(relative, "binary")?;
        }
        Ok(())
    }
}

/// Active and previous installation for one component.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComponentState {
    /// Currently active installation.
    pub active: InstalledRef,
    /// Last-known-good installation kept for rollback.
    pub previous: Option<InstalledRef>,
}

/// Toolchain state persisted in `state.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolchainState {
    /// State schema version.
    pub schema_version: u32,
    /// When true, installs are refused for the duration of a party.
    #[serde(default)]
    pub updates_frozen: bool,
    /// Component states keyed by component id.
    #[serde(default)]
    pub components: BTreeMap<String, ComponentState>,
}

impl Default for ToolchainState {
    fn default() -> Self {
        Self {
            schema_version: STATE_SCHEMA_VERSION,
            updates_frozen: false,
            components: BTreeMap::new(),
        }
    }
}

impl ToolchainState {
    /// Loads state from `<root>/state.json`, or returns an empty default state if missing.
    pub fn load(root: &Path) -> Result<Self, ToolchainError> {
        let path = root.join(STATE_FILE_NAME);
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => return Err(ToolchainError::Io(error)),
        };
        let state: Self = serde_json::from_str(&text)
            .map_err(|error| ToolchainError::State(format!("invalid state.json: {error}")))?;
        state.validate()?;
        Ok(state)
    }

    /// Validates state invariants.
    pub fn validate(&self) -> Result<(), ToolchainError> {
        if self.schema_version != STATE_SCHEMA_VERSION {
            return Err(ToolchainError::State(format!(
                "unsupported state schema_version {} (expected {STATE_SCHEMA_VERSION})",
                self.schema_version
            )));
        }
        for (component, state) in &self.components {
            if component.trim().is_empty() {
                return Err(ToolchainError::State(
                    "state contains an empty component id".to_owned(),
                ));
            }
            state.active.validate()?;
            if let Some(previous) = &state.previous {
                previous.validate()?;
            }
        }
        Ok(())
    }

    /// Writes the state atomically: JSON to a temp file in the root, fsync, then rename.
    pub fn write_atomic(&self, root: &Path) -> Result<(), ToolchainError> {
        self.validate()?;
        fs::create_dir_all(root)?;
        let temp_path = root.join(format!("{STATE_FILE_NAME}.tmp-{}", std::process::id()));
        let final_path = root.join(STATE_FILE_NAME);
        let json = serde_json::to_vec_pretty(self)
            .map_err(|error| ToolchainError::State(error.to_string()))?;

        let write_result = (|| -> Result<(), std::io::Error> {
            let mut file = File::create(&temp_path)?;
            file.write_all(&json)?;
            file.write_all(b"\n")?;
            file.sync_all()?;
            Ok(())
        })();

        if let Err(error) = write_result {
            let _ = fs::remove_file(&temp_path);
            return Err(ToolchainError::Io(error));
        }

        // On Windows, rename does not replace an existing destination file.
        #[cfg(windows)]
        if final_path.exists() {
            fs::remove_file(&final_path)?;
        }
        if let Err(error) = fs::rename(&temp_path, &final_path) {
            let _ = fs::remove_file(&temp_path);
            return Err(ToolchainError::Io(error));
        }
        Ok(())
    }
}

fn validate_relative_path(value: &str, field: &str) -> Result<(), ToolchainError> {
    if value.trim().is_empty() {
        return Err(ToolchainError::State(format!("{field} path is empty")));
    }
    let path = Path::new(value);
    if path.is_absolute() {
        return Err(ToolchainError::State(format!(
            "{field} path must be relative: {value}"
        )));
    }
    for component in path.components() {
        if !matches!(component, Component::Normal(_)) {
            return Err(ToolchainError::State(format!(
                "{field} path contains an unsafe component: {value}"
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_ref() -> InstalledRef {
        InstalledRef {
            version: "1.0.0".to_owned(),
            target: "aarch64-unknown-linux-gnu".to_owned(),
            dir: "components/yt-dlp/1.0.0/aarch64-unknown-linux-gnu".to_owned(),
            binaries: BTreeMap::from([("yt-dlp".to_owned(), "bin/yt-dlp".to_owned())]),
        }
    }

    #[test]
    fn missing_state_loads_default() {
        let dir = tempfile::tempdir().unwrap();
        let state = ToolchainState::load(dir.path()).unwrap();
        assert_eq!(state, ToolchainState::default());
        assert!(!state.updates_frozen);
        assert!(state.components.is_empty());
    }

    #[test]
    fn state_round_trips_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = ToolchainState {
            updates_frozen: true,
            ..ToolchainState::default()
        };
        state.components.insert(
            "yt-dlp".to_owned(),
            ComponentState {
                active: sample_ref(),
                previous: None,
            },
        );
        state.write_atomic(dir.path()).unwrap();
        let loaded = ToolchainState::load(dir.path()).unwrap();
        assert_eq!(loaded, state);
        assert!(dir.path().join("state.json").exists());
        // No temp files left behind.
        let leftovers: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn unsafe_paths_in_state_are_rejected() {
        let dir = tempfile::tempdir().unwrap().keep();
        let mut bad = sample_ref();
        bad.dir = "../escape".to_owned();
        let mut state = ToolchainState::default();
        state.components.insert(
            "yt-dlp".to_owned(),
            ComponentState {
                active: bad,
                previous: None,
            },
        );
        assert!(matches!(
            state.write_atomic(&dir),
            Err(ToolchainError::State(_))
        ));

        // Also reject an invalid path loaded from disk.
        let json = r#"{
          "schema_version": 1,
          "updates_frozen": false,
          "components": {
            "yt-dlp": {
              "active": {
                "version": "1.0.0",
                "target": "x",
                "dir": "components/yt-dlp/1.0.0/x",
                "binaries": { "yt-dlp": "/abs/path" }
              },
              "previous": null
            }
          }
        }"#;
        std::fs::write(dir.join("state.json"), json).unwrap();
        assert!(matches!(
            ToolchainState::load(&dir),
            Err(ToolchainError::State(_))
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_unknown_state_schema() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("state.json"),
            r#"{"schema_version": 99, "updates_frozen": false, "components": {}}"#,
        )
        .unwrap();
        assert!(matches!(
            ToolchainState::load(dir.path()),
            Err(ToolchainError::State(_))
        ));
    }

    #[test]
    fn binary_path_resolves_under_root() {
        let reference = sample_ref();
        let path = reference
            .binary_path(Path::new("/root"), "yt-dlp")
            .expect("known binary");
        assert_eq!(
            path,
            Path::new("/root/components/yt-dlp/1.0.0/aarch64-unknown-linux-gnu/bin/yt-dlp")
        );
        assert!(
            reference
                .binary_path(Path::new("/root"), "missing")
                .is_none()
        );
    }
}
