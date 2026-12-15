//! App-local install of the built-in Claude agent adapter:
//! `bun add --cwd …/isengard/agents/claude` — never global.

use std::fs;
use std::path::{Path, PathBuf};

/// npm package that speaks ACP on top of the Claude Agent SDK.
pub const CLAUDE_PACKAGE: &str = "@agentclientprotocol/claude-agent-acp";
/// Pinned on purpose — upgrade together with the `agent-client-protocol` crate.
pub const CLAUDE_VERSION: &str = "0.94.0";
/// Executable name in `node_modules/.bin` (and on `PATH` for global installs).
pub const CLAUDE_BIN: &str = "claude-agent-acp";

/// Root: `…/isengard/agents`.
pub fn agents_root() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("isengard")
        .join("agents")
}

fn claude_dir(root: &Path) -> PathBuf {
    root.join("claude")
}

/// The adapter's entry script under `root` (may not exist).
///
/// Deliberately not `node_modules/.bin/*`: on fresh Windows installs bun can
/// exit 0 and leave `.bin` empty. The package's own `dist/index.js` (the
/// `bin` target) is always there, and `run_on_bun` launches it directly.
pub fn claude_bin_in(root: &Path) -> PathBuf {
    claude_dir(root)
        .join("node_modules")
        .join(CLAUDE_PACKAGE)
        .join("dist")
        .join("index.js")
}

/// Installs the pinned Claude adapter app-locally (blocking — run off the UI thread).
pub fn install_claude() -> Result<(), String> {
    install_claude_in(&agents_root())
}

pub fn install_claude_in(root: &Path) -> Result<(), String> {
    let specs = [format!("{CLAUDE_PACKAGE}@{CLAUDE_VERSION}")];
    let dir = claude_dir(root);
    let bin = claude_bin_in(root);
    let first = crate::lsp::bun_install_with(&dir, &specs, &[])?;
    if bin.is_file() {
        return Ok(());
    }
    // bun can exit 0 and leave nothing behind (seen on Windows). Retry once
    // copying files instead of hardlinking them out of the cache.
    log::warn!(
        "claude agent: bun add left no {}; retrying with copyfile",
        bin.display()
    );
    let _ = fs::remove_dir_all(crate::runtime::bun_cache_dir());
    let second = crate::lsp::bun_install_with(&dir, &specs, &["--backend=copyfile"])?;
    if bin.is_file() {
        return Ok(());
    }
    let msg = missing_entry_message(&dir, &bin, &first, &second);
    log::warn!("{msg}");
    Err(msg)
}

/// What to tell the user (and the log) when bun reported success but the
/// adapter's entry script is not there.
fn missing_entry_message(dir: &Path, bin: &Path, first: &str, second: &str) -> String {
    let names = |p: &Path| -> String {
        let found: Vec<String> = fs::read_dir(p)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        if found.is_empty() {
            "nothing".into()
        } else {
            found.join(", ")
        }
    };
    let bun_version = crate::runtime::bun_path()
        .and_then(|bun| crate::process::command(bun).arg("--version").output().ok())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_else(|| "unknown".into());
    let output: String = format!("{first}\n{second}")
        .trim()
        .chars()
        .take(600)
        .collect();
    format!(
        "bun add ran twice but {} is missing.\nbun {bun_version}; {} has: {}; node_modules has: {}\nbun said: {}",
        bin.display(),
        dir.display(),
        names(dir),
        names(&dir.join("node_modules")),
        if output.is_empty() {
            "nothing"
        } else {
            &output
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_entry_is_the_package_script_not_a_bin_shim() {
        let bin = claude_bin_in(Path::new("/data/agents"));
        assert!(bin.starts_with("/data/agents/claude/node_modules"));
        assert!(!bin.components().any(|c| c.as_os_str() == ".bin"));
        assert!(bin.ends_with("dist/index.js"));
    }

    #[test]
    fn bun_add_runs_inside_the_folder_and_never_gets_cwd() {
        let pkg = Path::new("/data/ASUS 15/agents/claude");
        let cmd = crate::lsp::bun_add_command_for_test(pkg, &["a@1".into()]);
        assert_eq!(cmd.get_current_dir(), Some(pkg));
        let args: Vec<_> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args, ["add", "a@1"]);
    }

    /// Network: `cargo test claude_adapter_installs_app_locally -- --ignored`
    #[test]
    #[ignore]
    fn claude_adapter_installs_app_locally() {
        let tmp = tempfile::tempdir().unwrap();
        install_claude_in(tmp.path()).unwrap();
        assert!(claude_bin_in(tmp.path()).is_file());
    }
}
