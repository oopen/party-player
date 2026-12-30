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

fn git_branch() -> Option<String> {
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

fn main() {
    // Capture the branch at compile time for development builds only. Release builds,
    // including Android release APKs, omit branch information entirely.
    let profile = std::env::var("PROFILE").unwrap_or_default();
    if profile != "release" {
        println!("cargo:rerun-if-changed=../../../.git/HEAD");
        if let Some(branch) = git_branch() {
            println!("cargo:rustc-env=PARTY_PLAYER_GIT_BRANCH={branch}");
        }
    }
    tauri_build::build();
}
