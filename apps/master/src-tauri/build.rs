use std::process::Command;

fn sanitize_branch(raw: &str) -> Option<String> {
    let branch = raw.trim();
    if branch.is_empty() || branch == "HEAD" {
        return None;
    }
    let cleaned: String = branch
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-' | '/') {
                character
            } else {
                '-'
            }
        })
        .take(64)
        .collect();
    let cleaned = cleaned.trim_matches('/').trim_matches('-').to_owned();
    (!cleaned.is_empty()).then_some(cleaned)
}

fn sanitize_commit(raw: &str) -> Option<String> {
    let commit = raw.trim();
    if !(7..=40).contains(&commit.len())
        || !commit
            .chars()
            .all(|character| character.is_ascii_hexdigit())
    {
        return None;
    }
    Some(commit[..7].to_ascii_lowercase())
}

fn git_branch() -> Option<String> {
    if let Ok(value) = std::env::var("PARTY_PLAYER_GIT_BRANCH") {
        return sanitize_branch(&value);
    }
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").ok()?;
    let repo_root = std::path::Path::new(&manifest_dir).join("../../..");
    let output = Command::new("git")
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .current_dir(repo_root)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    sanitize_branch(&String::from_utf8_lossy(&output.stdout))
}

fn git_commit() -> Option<String> {
    if let Ok(value) = std::env::var("PARTY_PLAYER_GIT_COMMIT") {
        return sanitize_commit(&value);
    }
    if let Ok(value) = std::env::var("GITHUB_SHA") {
        return sanitize_commit(&value);
    }
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").ok()?;
    let repo_root = std::path::Path::new(&manifest_dir).join("../../..");
    let output = Command::new("git")
        .args(["rev-parse", "--short=7", "HEAD"])
        .current_dir(repo_root)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    sanitize_commit(&String::from_utf8_lossy(&output.stdout))
}

fn valid_version(raw: &str) -> bool {
    let parts: Vec<&str> = raw.trim().split('.').collect();
    parts.len() == 3
        && parts.iter().all(|part| {
            !part.is_empty() && part.chars().all(|character| character.is_ascii_digit())
        })
}

fn main() {
    println!("cargo:rerun-if-env-changed=PARTY_PLAYER_VERSION");
    println!("cargo:rerun-if-env-changed=PARTY_PLAYER_RELEASE_BUILD");
    println!("cargo:rerun-if-env-changed=PARTY_PLAYER_GIT_BRANCH");
    println!("cargo:rerun-if-env-changed=PARTY_PLAYER_GIT_COMMIT");

    if let Ok(version) = std::env::var("PARTY_PLAYER_VERSION") {
        let version = version.trim();
        if !valid_version(version) {
            panic!("PARTY_PLAYER_VERSION must be plain x.y.z (got '{version}')");
        }
        println!("cargo:rustc-env=PARTY_PLAYER_VERSION={version}");
    }

    // Development builds (anything that is not a tag release) carry the branch and
    // commit so the UI can make the build origin obvious.
    let release_build = std::env::var("PARTY_PLAYER_RELEASE_BUILD").as_deref() == Ok("1");
    if !release_build {
        println!("cargo:rerun-if-changed=../../../.git/HEAD");
        if let Some(branch) = git_branch() {
            println!("cargo:rustc-env=PARTY_PLAYER_GIT_BRANCH={branch}");
        }
        if let Some(commit) = git_commit() {
            println!("cargo:rustc-env=PARTY_PLAYER_GIT_COMMIT={commit}");
        }
    }
    tauri_build::build();
}
