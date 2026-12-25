//! Toolchain install state machine: fetch, verify, extract, smoke test, activate, rollback.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use sha2::{Digest, Sha256};
use tar::Archive;
use xz2::read::XzDecoder;

use crate::error::ToolchainError;
use crate::fetch::Fetcher;
use crate::manifest::{
    ArchiveKind, ArtifactManifest, BinarySpec, ToolchainManifest, current_target,
};
use crate::smoke::SmokeTester;
use crate::state::{ComponentState, InstalledRef, ToolchainState};

const STAGING_DIR: &str = "staging";
const COMPONENTS_DIR: &str = "components";
const BUNDLE_DIR: &str = "bundle";
const BIN_DIR: &str = "bin";

/// Result of an install request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallOutcome {
    /// Active installation after the operation.
    pub active: InstalledRef,
    /// Previous installation kept for rollback.
    pub previous: Option<InstalledRef>,
    /// True when the requested version was already active and nothing was downloaded.
    pub already_active: bool,
}

/// Manages verified, versioned tool installations under a toolchain root directory.
#[derive(Clone, Debug)]
pub struct ToolchainManager<F, S> {
    root: PathBuf,
    fetcher: F,
    smoke: S,
}

impl<F: Fetcher, S: SmokeTester> ToolchainManager<F, S> {
    /// Creates a manager rooted at `root`.
    pub fn new(root: impl Into<PathBuf>, fetcher: F, smoke: S) -> Self {
        Self {
            root: root.into(),
            fetcher,
            smoke,
        }
    }

    /// Returns the toolchain root directory.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Returns the borrowed smoke tester (useful for tests and diagnostics).
    #[must_use]
    pub fn smoke_tester(&self) -> &S {
        &self.smoke
    }

    /// Loads the persisted state.
    pub fn status(&self) -> Result<ToolchainState, ToolchainError> {
        ToolchainState::load(&self.root)
    }

    /// Freezes or unfreezes updates for all components and persists the flag.
    pub fn set_updates_frozen(&self, frozen: bool) -> Result<ToolchainState, ToolchainError> {
        let mut state = ToolchainState::load(&self.root)?;
        state.updates_frozen = frozen;
        state.write_atomic(&self.root)?;
        Ok(state)
    }

    /// Resolves a logical binary of the active installation to an absolute path.
    pub fn resolve_binary(
        &self,
        component_id: &str,
        binary: &str,
    ) -> Result<PathBuf, ToolchainError> {
        let state = ToolchainState::load(&self.root)?;
        let component = state
            .components
            .get(component_id)
            .ok_or_else(|| ToolchainError::ComponentNotInstalled(component_id.to_owned()))?;
        let path = component
            .active
            .binary_path(&self.root, binary)
            .ok_or_else(|| ToolchainError::BinaryNotInstalled {
                component: component_id.to_owned(),
                binary: binary.to_owned(),
            })?;
        if !path.is_file() {
            return Err(ToolchainError::State(format!(
                "installed binary is missing on disk: {}",
                path.display()
            )));
        }
        Ok(path)
    }

    /// Installs the component version pinned in `manifest` for the running target.
    ///
    /// Steps: reject frozen state, resolve artifact, download to staging, verify SHA-256, extract
    /// binaries safely, smoke-test each binary, atomically activate the versioned directory and
    /// persist state with the prior active version as `previous`.
    pub fn install(
        &self,
        manifest: &ToolchainManifest,
        component_id: &str,
    ) -> Result<InstallOutcome, ToolchainError> {
        let mut state = ToolchainState::load(&self.root)?;
        if state.updates_frozen {
            return Err(ToolchainError::UpdatesFrozen);
        }
        manifest.validate()?;

        let component = manifest
            .component(component_id)
            .ok_or_else(|| ToolchainError::UnknownComponent(component_id.to_owned()))?;
        let target = current_target();
        let artifact = component.artifact_for_target(target).ok_or_else(|| {
            ToolchainError::NoArtifactForTarget {
                component: component_id.to_owned(),
                target: target.to_owned(),
            }
        })?;

        if let Some(existing) = state.components.get(component_id)
            && existing.active.version == component.version
            && existing.active.target == target
        {
            return Ok(InstallOutcome {
                active: existing.active.clone(),
                previous: existing.previous.clone(),
                already_active: true,
            });
        }

        let staging_root = self.root.join(STAGING_DIR);
        fs::create_dir_all(&staging_root)?;
        let work_dir = tempfile::Builder::new()
            .prefix("install-")
            .tempdir_in(&staging_root)?;

        let artifact_path = work_dir.path().join("artifact");
        self.fetcher.fetch(&artifact.url, &artifact_path)?;
        verify_sha256(&artifact_path, &artifact.sha256)?;

        let bundle_dir = work_dir.path().join(BUNDLE_DIR);
        let bin_dir = bundle_dir.join(BIN_DIR);
        fs::create_dir_all(&bin_dir)?;
        prepare_binaries(artifact, &artifact_path, work_dir.path(), &bin_dir)?;

        for spec in &artifact.binaries {
            let staged_binary = bin_dir.join(&spec.name);
            self.smoke
                .check(&staged_binary, &spec.smoke_args)
                .map_err(|error| ToolchainError::SmokeTestFailed {
                    binary: spec.name.clone(),
                    reason: error.to_string(),
                })?;
        }

        let relative_dir = format!(
            "{COMPONENTS_DIR}/{component_id}/{version}/{target}",
            version = component.version
        );
        let final_dir = self.root.join(&relative_dir);
        if let Some(parent) = final_dir.parent() {
            fs::create_dir_all(parent)?;
        }
        if final_dir.exists() {
            fs::remove_dir_all(&final_dir)?;
        }
        fs::rename(&bundle_dir, &final_dir)?;

        let binaries = artifact
            .binaries
            .iter()
            .map(|spec| (spec.name.clone(), format!("{BIN_DIR}/{}", spec.name)))
            .collect::<BTreeMap<_, _>>();
        let active = InstalledRef {
            version: component.version.clone(),
            target: target.to_owned(),
            dir: relative_dir,
            binaries,
        };

        let previous = state
            .components
            .get(component_id)
            .map(|existing| existing.active.clone())
            .filter(|old| old.version != active.version || old.target != active.target);
        state.components.insert(
            component_id.to_owned(),
            ComponentState {
                active: active.clone(),
                previous: previous.clone(),
            },
        );
        state.write_atomic(&self.root)?;

        Ok(InstallOutcome {
            active,
            previous,
            already_active: false,
        })
    }

    /// Rolls back a component to its `previous` installation, making the old active version the
    /// new `previous` (so a rollback can itself be undone).
    pub fn rollback(&self, component_id: &str) -> Result<InstalledRef, ToolchainError> {
        let mut state = ToolchainState::load(&self.root)?;
        let component = state
            .components
            .get_mut(component_id)
            .ok_or_else(|| ToolchainError::ComponentNotInstalled(component_id.to_owned()))?;
        let previous = component
            .previous
            .clone()
            .ok_or_else(|| ToolchainError::NoPreviousVersion(component_id.to_owned()))?;

        let previous_dir = self.root.join(&previous.dir);
        if !previous_dir.is_dir() {
            return Err(ToolchainError::State(format!(
                "previous installation directory is missing: {}",
                previous.dir
            )));
        }

        let old_active = std::mem::replace(&mut component.active, previous);
        component.previous = Some(old_active);
        let active = component.active.clone();
        state.write_atomic(&self.root)?;
        Ok(active)
    }
}

/// Computes the lowercase hex SHA-256 of a file.
pub fn sha256_file(path: &Path) -> Result<String, ToolchainError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Verifies a file against an expected SHA-256 (case-insensitive hex).
pub fn verify_sha256(path: &Path, expected: &str) -> Result<(), ToolchainError> {
    let actual = sha256_file(path)?;
    if !actual.eq_ignore_ascii_case(expected) {
        return Err(ToolchainError::ChecksumMismatch {
            expected: expected.to_owned(),
            actual,
        });
    }
    Ok(())
}

fn prepare_binaries(
    artifact: &ArtifactManifest,
    artifact_path: &Path,
    work_dir: &Path,
    bin_dir: &Path,
) -> Result<(), ToolchainError> {
    match artifact.archive {
        ArchiveKind::Raw => {
            let spec = artifact.binaries.first().ok_or_else(|| {
                ToolchainError::InvalidManifest("raw artifact has no binary".to_owned())
            })?;
            let destination = bin_dir.join(&spec.name);
            fs::copy(artifact_path, &destination)?;
            set_executable(&destination)?;
            Ok(())
        }
        ArchiveKind::Zip | ArchiveKind::TarXz => {
            let extract_dir = work_dir.join("extract");
            fs::create_dir_all(&extract_dir)?;
            match artifact.archive {
                ArchiveKind::Zip => extract_zip(artifact_path, &extract_dir)?,
                ArchiveKind::TarXz => extract_tar_xz(artifact_path, &extract_dir)?,
                ArchiveKind::Raw => {}
            }
            let files = list_files(&extract_dir)?;
            for spec in &artifact.binaries {
                let found = find_binary(&files, spec)?;
                let destination = bin_dir.join(&spec.name);
                fs::copy(extract_dir.join(&found), &destination)?;
                set_executable(&destination)?;
            }
            Ok(())
        }
    }
}

fn extract_zip(archive_path: &Path, dest: &Path) -> Result<(), ToolchainError> {
    let file = File::open(archive_path)?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|error| ToolchainError::Archive(error.to_string()))?;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|error| ToolchainError::Archive(error.to_string()))?;
        let Some(enclosed) = entry.enclosed_name() else {
            let name = entry
                .name()
                .map(|name| name.into_owned())
                .unwrap_or_else(|_| "<invalid zip entry name>".to_owned());
            return Err(ToolchainError::UnsafeArchiveEntry(name));
        };
        if let Some(mode) = entry.unix_mode()
            && mode & 0o170000 == 0o120000
        {
            let name = entry
                .name()
                .map(|name| name.into_owned())
                .unwrap_or_else(|_| "<invalid zip entry name>".to_owned());
            return Err(ToolchainError::UnsafeArchiveEntry(name));
        }
        let out_path = dest.join(&enclosed);
        if entry.is_dir() {
            fs::create_dir_all(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out_file = File::create(&out_path)?;
            io::copy(&mut entry, &mut out_file)?;
        }
    }
    Ok(())
}

fn extract_tar_xz(archive_path: &Path, dest: &Path) -> Result<(), ToolchainError> {
    let file = File::open(archive_path)?;
    let decoder = XzDecoder::new(file);
    let mut archive = Archive::new(decoder);
    let entries = archive
        .entries()
        .map_err(|error| ToolchainError::Archive(error.to_string()))?;
    for entry in entries {
        let mut entry = entry.map_err(|error| ToolchainError::Archive(error.to_string()))?;
        let path = entry
            .path()
            .map_err(|error| ToolchainError::Archive(error.to_string()))?
            .into_owned();
        if !is_safe_archive_path(&path) {
            return Err(ToolchainError::UnsafeArchiveEntry(
                path.display().to_string(),
            ));
        }
        let entry_type = entry.header().entry_type();
        if entry_type.is_dir() {
            fs::create_dir_all(dest.join(&path))?;
        } else if entry_type.is_file() {
            let unpacked = entry
                .unpack_in(dest)
                .map_err(|error| ToolchainError::Archive(error.to_string()))?;
            if !unpacked {
                return Err(ToolchainError::UnsafeArchiveEntry(
                    path.display().to_string(),
                ));
            }
        } else {
            return Err(ToolchainError::UnsafeArchiveEntry(format!(
                "{} (type {:?})",
                path.display(),
                entry_type
            )));
        }
    }
    Ok(())
}

fn is_safe_archive_path(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && !path.is_absolute()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_) | Component::CurDir))
}

fn list_files(root: &Path) -> Result<Vec<String>, ToolchainError> {
    let mut files = Vec::new();
    collect_files(root, root, &mut files)?;
    files.sort();
    Ok(files)
}

fn collect_files(root: &Path, dir: &Path, files: &mut Vec<String>) -> Result<(), ToolchainError> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            collect_files(root, &path, files)?;
        } else if file_type.is_file() {
            let relative = path.strip_prefix(root).map_err(|_| {
                ToolchainError::Archive(format!("path escaped extraction root: {}", path.display()))
            })?;
            let normalized = relative
                .components()
                .map(|component| component.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            files.push(normalized);
        }
    }
    Ok(())
}

fn find_binary(files: &[String], spec: &BinarySpec) -> Result<String, ToolchainError> {
    let declared = spec.path.trim().trim_start_matches("./").replace('\\', "/");
    let declared = declared.trim_start_matches('/');
    if declared.is_empty()
        || declared
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(ToolchainError::InvalidManifest(format!(
            "invalid binary path for {}",
            spec.name
        )));
    }

    if let Some(exact) = files.iter().find(|file| file.as_str() == declared) {
        return Ok(exact.clone());
    }
    let suffix = format!("/{declared}");
    let matches: Vec<&String> = files
        .iter()
        .filter(|file| file.ends_with(&suffix))
        .collect();
    match matches.as_slice() {
        [single] => Ok((*single).clone()),
        [] => Err(ToolchainError::MissingBinary(declared.to_owned())),
        _ => Err(ToolchainError::Archive(format!(
            "ambiguous binary path {declared}: {} candidates",
            matches.len()
        ))),
    }
}

fn set_executable(path: &Path) -> Result<(), ToolchainError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(path)?.permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(path, permissions)?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}
