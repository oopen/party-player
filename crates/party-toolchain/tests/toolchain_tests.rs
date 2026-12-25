use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::rc::Rc;

use party_toolchain::{
    ArchiveKind, ArtifactManifest, BinarySpec, Channel, ComponentManifest, Fetcher,
    ProcessSmokeTester, SmokeTester, ToolchainError, ToolchainManager, ToolchainManifest,
    current_target,
};
use sha2::{Digest, Sha256};

const URL_V1: &str = "https://example.invalid/tool-v1";
const URL_V2: &str = "https://example.invalid/tool-v2";
const URL_ZIP: &str = "https://example.invalid/deno.zip";

#[derive(Clone, Default)]
struct FakeFetcher {
    artifacts: BTreeMap<String, Vec<u8>>,
    calls: Rc<RefCell<usize>>,
}

impl FakeFetcher {
    fn with(mut self, url: &str, bytes: &[u8]) -> Self {
        self.artifacts.insert(url.to_owned(), bytes.to_vec());
        self
    }

    fn call_count(&self) -> usize {
        *self.calls.borrow()
    }
}

impl Fetcher for FakeFetcher {
    fn fetch(&self, url: &str, dest: &Path) -> Result<u64, ToolchainError> {
        *self.calls.borrow_mut() += 1;
        let bytes = self.artifacts.get(url).ok_or_else(|| {
            ToolchainError::Download(format!("no fake artifact registered for {url}"))
        })?;
        std::fs::write(dest, bytes)?;
        Ok(bytes.len() as u64)
    }
}

#[derive(Clone, Default)]
struct FakeSmoke {
    fail_on_substring: Option<String>,
    calls: Rc<RefCell<Vec<String>>>,
}

impl FakeSmoke {
    fn failing_on(substring: &str) -> Self {
        Self {
            fail_on_substring: Some(substring.to_owned()),
            ..Self::default()
        }
    }

    fn calls(&self) -> Vec<String> {
        self.calls.borrow().clone()
    }
}

impl SmokeTester for FakeSmoke {
    fn check(&self, binary: &Path, args: &[String]) -> Result<String, ToolchainError> {
        let display = binary.display().to_string();
        self.calls
            .borrow_mut()
            .push(format!("{display} {}", args.join(" ")));
        if self
            .fail_on_substring
            .as_deref()
            .is_some_and(|needle| display.contains(needle))
        {
            return Err(ToolchainError::SmokeTestFailed {
                binary: display,
                reason: "injected failure".to_owned(),
            });
        }
        Ok("fake 1.0.0".to_owned())
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn raw_spec() -> BinarySpec {
    BinarySpec {
        name: "yt-dlp".to_owned(),
        path: "yt-dlp".to_owned(),
        smoke_args: vec!["--version".to_owned()],
    }
}

fn manifest_with(
    version: &str,
    target: &str,
    url: &str,
    sha256: &str,
    archive: ArchiveKind,
    binaries: Vec<BinarySpec>,
) -> ToolchainManifest {
    ToolchainManifest {
        schema_version: 1,
        components: vec![ComponentManifest {
            id: "yt-dlp".to_owned(),
            version: version.to_owned(),
            channel: Channel::Nightly,
            license: "GPL-3.0-or-later".to_owned(),
            source_url: "https://example.invalid/release".to_owned(),
            artifacts: vec![ArtifactManifest {
                target: target.to_owned(),
                url: url.to_owned(),
                sha256: sha256.to_owned(),
                archive,
                binaries,
            }],
        }],
    }
}

fn raw_manifest(version: &str, url: &str, bytes: &[u8]) -> ToolchainManifest {
    manifest_with(
        version,
        current_target(),
        url,
        &sha256_hex(bytes),
        ArchiveKind::Raw,
        vec![raw_spec()],
    )
}

fn make_manager(
    root: &Path,
    fetcher: FakeFetcher,
    smoke: FakeSmoke,
) -> ToolchainManager<FakeFetcher, FakeSmoke> {
    ToolchainManager::new(root, fetcher, smoke)
}

fn zip_fixture(name: &str, bytes: &[u8]) -> Vec<u8> {
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        writer.start_file(name, options).expect("start zip entry");
        writer.write_all(bytes).expect("write zip entry");
        writer.finish().expect("finish zip");
    }
    cursor.into_inner()
}

fn tar_xz_fixture(path: &str, bytes: &[u8]) -> Vec<u8> {
    let encoder = xz2::write::XzEncoder::new(Vec::new(), 1);
    let mut builder = tar::Builder::new(encoder);
    let mut header = tar::Header::new_gnu();
    header.set_size(bytes.len() as u64);
    header.set_mode(0o755);
    header.set_cksum();
    builder
        .append_data(&mut header, path, bytes)
        .expect("append tar entry");
    let encoder = builder.into_inner().expect("finish tar");
    encoder.finish().expect("finish xz")
}

#[test]
fn installs_raw_binary_smoke_tests_and_resolves_path() {
    let dir = tempfile::tempdir().unwrap();
    let binary = b"#!/bin/sh\necho fake 1.0.0\n";
    let fetcher = FakeFetcher::default().with(URL_V1, binary);
    let smoke = FakeSmoke::default();
    let manager = make_manager(dir.path(), fetcher.clone(), smoke.clone());
    let manifest = raw_manifest("1.0.0", URL_V1, binary);

    let outcome = manager.install(&manifest, "yt-dlp").expect("install");
    assert!(!outcome.already_active);
    assert_eq!(outcome.active.version, "1.0.0");
    assert!(outcome.previous.is_none());
    assert_eq!(fetcher.call_count(), 1);

    let binary_path = manager.resolve_binary("yt-dlp", "yt-dlp").expect("binary");
    assert!(binary_path.is_file());
    assert_eq!(std::fs::read(&binary_path).unwrap(), binary);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&binary_path)
            .unwrap()
            .permissions()
            .mode();
        assert_ne!(mode & 0o111, 0);
    }
    let calls = smoke.calls();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].ends_with("--version"));

    let state = manager.status().unwrap();
    let component = state.components.get("yt-dlp").expect("component state");
    assert_eq!(component.active.version, "1.0.0");
    // Staging is clean after a successful install.
    let staging = dir.path().join("staging");
    let leftovers = std::fs::read_dir(&staging).unwrap().count();
    assert_eq!(leftovers, 0);
}

#[test]
fn already_active_install_is_a_noop_without_download() {
    let dir = tempfile::tempdir().unwrap();
    let binary = b"binary-v1";
    let fetcher = FakeFetcher::default().with(URL_V1, binary);
    let manager = make_manager(dir.path(), fetcher.clone(), FakeSmoke::default());
    let manifest = raw_manifest("1.0.0", URL_V1, binary);
    manager.install(&manifest, "yt-dlp").unwrap();

    let second = manager.install(&manifest, "yt-dlp").unwrap();
    assert!(second.already_active);
    assert_eq!(second.active.version, "1.0.0");
    assert_eq!(fetcher.call_count(), 1);
}

#[test]
fn second_install_sets_previous_and_rollback_swaps_active() {
    let dir = tempfile::tempdir().unwrap();
    let v1 = b"binary-v1";
    let v2 = b"binary-v2";
    let fetcher = FakeFetcher::default().with(URL_V1, v1).with(URL_V2, v2);
    let manager = make_manager(dir.path(), fetcher, FakeSmoke::default());

    manager
        .install(&raw_manifest("1.0.0", URL_V1, v1), "yt-dlp")
        .unwrap();
    let second = manager
        .install(&raw_manifest("2.0.0", URL_V2, v2), "yt-dlp")
        .unwrap();
    assert_eq!(second.active.version, "2.0.0");
    assert_eq!(
        second.previous.as_ref().map(|p| p.version.as_str()),
        Some("1.0.0")
    );
    let v2_path = manager.resolve_binary("yt-dlp", "yt-dlp").unwrap();
    assert_eq!(std::fs::read(&v2_path).unwrap(), v2);

    let rolled_back = manager.rollback("yt-dlp").unwrap();
    assert_eq!(rolled_back.version, "1.0.0");
    let v1_path = manager.resolve_binary("yt-dlp", "yt-dlp").unwrap();
    assert_eq!(std::fs::read(&v1_path).unwrap(), v1);
    let state = manager.status().unwrap();
    assert_eq!(
        state.components["yt-dlp"]
            .previous
            .as_ref()
            .unwrap()
            .version,
        "2.0.0"
    );

    // A second rollback toggles back to v2.
    let toggled = manager.rollback("yt-dlp").unwrap();
    assert_eq!(toggled.version, "2.0.0");
}

#[test]
fn rollback_without_previous_or_component_fails() {
    let dir = tempfile::tempdir().unwrap();
    let manager = make_manager(dir.path(), FakeFetcher::default(), FakeSmoke::default());
    assert!(matches!(
        manager.rollback("yt-dlp"),
        Err(ToolchainError::ComponentNotInstalled(_))
    ));

    let binary = b"binary-v1";
    let manager = make_manager(
        dir.path(),
        FakeFetcher::default().with(URL_V1, binary),
        FakeSmoke::default(),
    );
    manager
        .install(&raw_manifest("1.0.0", URL_V1, binary), "yt-dlp")
        .unwrap();
    assert!(matches!(
        manager.rollback("yt-dlp"),
        Err(ToolchainError::NoPreviousVersion(_))
    ));
}

#[test]
fn tampered_artifact_is_rejected_before_smoke_or_activation() {
    let dir = tempfile::tempdir().unwrap();
    let good = b"binary-v1";
    let tampered = b"binary-evil";
    let mut manifest = raw_manifest("1.0.0", URL_V1, good);
    // The pinned checksum is for `good`, the fetcher returns `tampered`.
    manifest.components[0].artifacts[0].sha256 = sha256_hex(good);
    let fetcher = FakeFetcher::default().with(URL_V1, tampered);
    let smoke = FakeSmoke::default();
    let manager = make_manager(dir.path(), fetcher, smoke.clone());

    let error = manager.install(&manifest, "yt-dlp").unwrap_err();
    match error {
        ToolchainError::ChecksumMismatch { expected, actual } => {
            assert_eq!(expected, sha256_hex(good));
            assert_eq!(actual, sha256_hex(tampered));
        }
        other => panic!("unexpected error: {other}"),
    }
    assert!(
        smoke.calls().is_empty(),
        "smoke test must not run on tampered data"
    );
    assert!(manager.status().unwrap().components.is_empty());
    assert!(!dir.path().join("components").exists());
    assert_eq!(
        std::fs::read_dir(dir.path().join("staging"))
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn smoke_failure_prevents_activation_and_cleans_staging() {
    let dir = tempfile::tempdir().unwrap();
    let binary = b"binary-v1";
    let fetcher = FakeFetcher::default().with(URL_V1, binary);
    let smoke = FakeSmoke::failing_on("yt-dlp");
    let manager = make_manager(dir.path(), fetcher, smoke);

    let error = manager
        .install(&raw_manifest("1.0.0", URL_V1, binary), "yt-dlp")
        .unwrap_err();
    match error {
        ToolchainError::SmokeTestFailed { binary, .. } => assert_eq!(binary, "yt-dlp"),
        other => panic!("unexpected error: {other}"),
    }
    assert!(manager.status().unwrap().components.is_empty());
    assert!(!manager.resolve_binary("yt-dlp", "yt-dlp").is_ok());
    assert_eq!(
        std::fs::read_dir(dir.path().join("staging"))
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn updates_frozen_refuses_before_download() {
    let dir = tempfile::tempdir().unwrap();
    let fetcher = FakeFetcher::default();
    let manager = make_manager(dir.path(), fetcher.clone(), FakeSmoke::default());
    let state = manager.set_updates_frozen(true).unwrap();
    assert!(state.updates_frozen);

    let manifest = raw_manifest("1.0.0", URL_V1, b"unused");
    let error = manager.install(&manifest, "yt-dlp").unwrap_err();
    assert!(matches!(error, ToolchainError::UpdatesFrozen));
    assert_eq!(fetcher.call_count(), 0);
    assert!(manager.status().unwrap().components.is_empty());

    manager.set_updates_frozen(false).unwrap();
    let fetcher = FakeFetcher::default().with(URL_V1, b"binary-v1");
    let manager = make_manager(dir.path(), fetcher, FakeSmoke::default());
    manager
        .install(&raw_manifest("1.0.0", URL_V1, b"binary-v1"), "yt-dlp")
        .expect("install works after unfreeze");
}

#[test]
fn zip_artifact_installs_declared_binary() {
    let dir = tempfile::tempdir().unwrap();
    let binary = b"#!/bin/sh\necho deno 2.9.10\n";
    let zip_bytes = zip_fixture("bundle/deno", binary);

    let manifest = ToolchainManifest {
        schema_version: 1,
        components: vec![ComponentManifest {
            id: "deno".to_owned(),
            version: "2.9.10".to_owned(),
            channel: Channel::Stable,
            license: "MIT".to_owned(),
            source_url: "https://example.invalid/deno".to_owned(),
            artifacts: vec![ArtifactManifest {
                target: current_target().to_owned(),
                url: URL_ZIP.to_owned(),
                sha256: sha256_hex(&zip_bytes),
                archive: ArchiveKind::Zip,
                binaries: vec![BinarySpec {
                    name: "deno".to_owned(),
                    path: "bundle/deno".to_owned(),
                    smoke_args: vec!["--version".to_owned()],
                }],
            }],
        }],
    };
    let fetcher = FakeFetcher::default().with(URL_ZIP, &zip_bytes);
    let manager = make_manager(dir.path(), fetcher, FakeSmoke::default());
    let outcome = manager.install(&manifest, "deno").expect("zip install");
    assert_eq!(outcome.active.version, "2.9.10");
    let path = manager.resolve_binary("deno", "deno").unwrap();
    assert_eq!(std::fs::read(path).unwrap(), binary);
}

#[test]
fn tar_xz_artifact_locates_binary_by_path_suffix() {
    let dir = tempfile::tempdir().unwrap();
    let binary = b"#!/bin/sh\necho ffmpeg 9.1\n";
    let archive = tar_xz_fixture("ffmpeg-test/bin/ffprobe", binary);
    let url = "https://example.invalid/ffmpeg.tar.xz";
    let manifest = manifest_with(
        "9.1",
        current_target(),
        url,
        &sha256_hex(&archive),
        ArchiveKind::TarXz,
        vec![BinarySpec {
            name: "ffprobe".to_owned(),
            path: "bin/ffprobe".to_owned(),
            smoke_args: vec!["-version".to_owned()],
        }],
    );
    let fetcher = FakeFetcher::default().with(url, &archive);
    let manager = make_manager(dir.path(), fetcher, FakeSmoke::default());
    manager.install(&manifest, "yt-dlp").unwrap();
    let path = manager.resolve_binary("yt-dlp", "ffprobe").unwrap();
    assert_eq!(std::fs::read(path).unwrap(), binary);
}

#[test]
fn zip_path_traversal_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let evil_zip = zip_fixture("../escape.txt", b"evil");
    let manifest = manifest_with(
        "1.0.0",
        current_target(),
        URL_V1,
        &sha256_hex(&evil_zip),
        ArchiveKind::Zip,
        vec![BinarySpec {
            name: "yt-dlp".to_owned(),
            path: "escape.txt".to_owned(),
            smoke_args: vec![],
        }],
    );
    let fetcher = FakeFetcher::default().with(URL_V1, &evil_zip);
    let manager = make_manager(dir.path(), fetcher, FakeSmoke::default());
    let error = manager.install(&manifest, "yt-dlp").unwrap_err();
    assert!(matches!(error, ToolchainError::UnsafeArchiveEntry(_)));
    assert!(!dir.path().join("escape.txt").exists());
    assert!(!dir.path().parent().unwrap().join("escape.txt").exists());
    assert!(manager.status().unwrap().components.is_empty());
}

#[test]
fn missing_target_and_unknown_component_are_explicit_errors() {
    let dir = tempfile::tempdir().unwrap();
    let binary = b"binary-v1";
    let manifest = manifest_with(
        "1.0.0",
        "wasm32-unknown-unknown",
        URL_V1,
        &sha256_hex(binary),
        ArchiveKind::Raw,
        vec![raw_spec()],
    );
    let fetcher = FakeFetcher::default().with(URL_V1, binary);
    let manager = make_manager(dir.path(), fetcher.clone(), FakeSmoke::default());
    let error = manager.install(&manifest, "yt-dlp").unwrap_err();
    assert!(matches!(error, ToolchainError::NoArtifactForTarget { .. }));
    assert_eq!(fetcher.call_count(), 0);

    let valid = raw_manifest("1.0.0", URL_V1, binary);
    let error = manager.install(&valid, "deno").unwrap_err();
    assert!(matches!(error, ToolchainError::UnknownComponent(_)));
    assert_eq!(fetcher.call_count(), 0);
}

#[test]
fn invalid_manifest_is_rejected_before_download() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = manifest_with(
        "1.0.0",
        current_target(),
        URL_V1,
        "not-a-sha",
        ArchiveKind::Raw,
        vec![raw_spec()],
    );
    let fetcher = FakeFetcher::default();
    let manager = make_manager(dir.path(), fetcher.clone(), FakeSmoke::default());
    let error = manager.install(&manifest, "yt-dlp").unwrap_err();
    assert!(matches!(error, ToolchainError::InvalidManifest(_)));
    assert_eq!(fetcher.call_count(), 0);
}

#[test]
fn missing_declared_binary_in_zip_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let zip_bytes = zip_fixture("bundle/other", b"not the binary");
    let manifest = manifest_with(
        "1.0.0",
        current_target(),
        URL_ZIP,
        &sha256_hex(&zip_bytes),
        ArchiveKind::Zip,
        vec![BinarySpec {
            name: "deno".to_owned(),
            path: "bundle/deno".to_owned(),
            smoke_args: vec![],
        }],
    );
    let fetcher = FakeFetcher::default().with(URL_ZIP, &zip_bytes);
    let manager = make_manager(dir.path(), fetcher, FakeSmoke::default());
    let error = manager.install(&manifest, "yt-dlp").unwrap_err();
    assert!(matches!(error, ToolchainError::MissingBinary(_)));
}

#[test]
fn process_smoke_tester_runs_real_process() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("ok.sh");
    std::fs::write(&script, b"#!/bin/sh\necho real-version-1\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let tester = ProcessSmokeTester;
        let output = tester.check(&script, &[]).expect("script runs");
        assert_eq!(output, "real-version-1");
        let failing = dir.path().join("fail.sh");
        std::fs::write(&failing, b"#!/bin/sh\necho boom >&2\nexit 3\n").unwrap();
        std::fs::set_permissions(&failing, std::fs::Permissions::from_mode(0o755)).unwrap();
        let error = tester.check(&failing, &[]).unwrap_err();
        assert!(matches!(error, ToolchainError::SmokeTestFailed { .. }));
    }
    #[cfg(not(unix))]
    {
        let _ = script;
    }
}
