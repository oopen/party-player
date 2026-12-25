//! Developer and M0-spike CLI for the managed media toolchain.

use std::path::PathBuf;
use std::process::Command;

use party_toolchain::{
    ProcessSmokeTester, ToolchainError, ToolchainManager, ToolchainManifest, UreqFetcher,
    current_target,
};

const DEFAULT_MANIFEST: &str = "manifests/dev-linux-aarch64.json";

struct Cli {
    root: PathBuf,
    manifest: PathBuf,
    command: Vec<String>,
}

fn main() {
    match run() {
        Ok(code) => std::process::exit(code),
        Err(error) => {
            eprintln!("error: {error}");
            std::process::exit(1);
        }
    }
}

fn run() -> Result<i32, ToolchainError> {
    let cli = match parse_args()? {
        Some(cli) => cli,
        None => return Ok(0),
    };
    let Some((command, rest)) = cli.command.split_first() else {
        print_help();
        return Err(ToolchainError::Process("missing command".to_owned()));
    };
    let command = command.as_str();
    let manager = ToolchainManager::new(&cli.root, UreqFetcher::new(), ProcessSmokeTester);

    match command {
        "install" => {
            let component = rest
                .first()
                .ok_or_else(|| ToolchainError::Process("usage: install <component>".to_owned()))?;
            let manifest = ToolchainManifest::from_path(&cli.manifest)?;
            let outcome = manager.install(&manifest, component)?;
            if outcome.already_active {
                println!(
                    "{component} {} already active for {}",
                    outcome.active.version, outcome.active.target
                );
            } else {
                println!(
                    "installed {component} {} for {} -> {}",
                    outcome.active.version, outcome.active.target, outcome.active.dir
                );
                if let Some(previous) = &outcome.previous {
                    println!("previous kept: {} ({})", previous.version, previous.dir);
                }
            }
            Ok(0)
        }
        "status" => {
            let state = manager.status()?;
            println!("root: {}", cli.root.display());
            println!("updates_frozen: {}", state.updates_frozen);
            if state.components.is_empty() {
                println!("components: none");
            }
            for (id, component) in &state.components {
                println!(
                    "{id}: active={} target={} dir={}",
                    component.active.version, component.active.target, component.active.dir
                );
                if let Some(previous) = &component.previous {
                    println!(
                        "  previous: {} target={} dir={}",
                        previous.version, previous.target, previous.dir
                    );
                }
                for (name, relative) in &component.active.binaries {
                    let path = manager.root().join(&component.active.dir).join(relative);
                    println!("  binary {name}: {}", path.display());
                }
            }
            Ok(0)
        }
        "rollback" => {
            let component = rest
                .first()
                .ok_or_else(|| ToolchainError::Process("usage: rollback <component>".to_owned()))?;
            let active = manager.rollback(component)?;
            println!(
                "rolled back {component} to {} ({})",
                active.version, active.dir
            );
            Ok(0)
        }
        "run" => {
            let component = rest.first().ok_or_else(|| {
                ToolchainError::Process("usage: run <component> <binary> [args...]".to_owned())
            })?;
            let binary = rest.get(1).ok_or_else(|| {
                ToolchainError::Process("usage: run <component> <binary> [args...]".to_owned())
            })?;
            let args = rest.get(2..).unwrap_or(&[]);
            let path = manager.resolve_binary(component, binary)?;
            let status = Command::new(&path)
                .args(args)
                .status()
                .map_err(|error| ToolchainError::Process(error.to_string()))?;
            Ok(status.code().unwrap_or(1))
        }
        "set-frozen" => {
            let value = rest.first().ok_or_else(|| {
                ToolchainError::Process("usage: set-frozen <true|false>".to_owned())
            })?;
            let frozen = match value.as_str() {
                "true" | "1" => true,
                "false" | "0" => false,
                _ => {
                    return Err(ToolchainError::Process(
                        "set-frozen expects true or false".to_owned(),
                    ));
                }
            };
            manager.set_updates_frozen(frozen)?;
            println!("updates_frozen: {frozen}");
            Ok(0)
        }
        "list-target" => {
            println!("{}", current_target());
            Ok(0)
        }
        other => Err(ToolchainError::Process(format!(
            "unknown command: {other} (try --help)"
        ))),
    }
}

fn parse_args() -> Result<Option<Cli>, ToolchainError> {
    let mut root = std::env::var_os("PARTY_PLAYER_TOOLCHAIN_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(".party-player/toolchain"));
    let mut manifest = PathBuf::from(DEFAULT_MANIFEST);
    let mut command = Vec::new();
    let mut iter = std::env::args().skip(1);
    while let Some(arg) = iter.next() {
        if !command.is_empty() {
            command.push(arg);
            continue;
        }
        match arg.as_str() {
            "-h" | "--help" => {
                print_help();
                return Ok(None);
            }
            "--root" => {
                let value = iter
                    .next()
                    .ok_or_else(|| ToolchainError::Process("--root requires a value".to_owned()))?;
                root = PathBuf::from(value);
            }
            "--manifest" => {
                let value = iter.next().ok_or_else(|| {
                    ToolchainError::Process("--manifest requires a value".to_owned())
                })?;
                manifest = PathBuf::from(value);
            }
            _ => command.push(arg),
        }
    }
    Ok(Some(Cli {
        root,
        manifest,
        command,
    }))
}

fn print_help() {
    println!(
        "party-toolchain — managed media toolchain\n\n\
         Usage: party-toolchain [--root DIR] [--manifest PATH] <command>\n\n\
         Commands:\n  \
           install <component>                 Download, verify, smoke-test and activate\n  \
           status                              Show active and previous installations\n  \
           rollback <component>                Switch back to the previous installation\n  \
           run <component> <binary> [args...]  Run a managed binary\n  \
           set-frozen <true|false>             Freeze or unfreeze updates\n  \
           list-target                         Print the current target triple\n"
    );
}
