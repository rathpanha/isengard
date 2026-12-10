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
    crate::lsp::bun_install(
        &claude_dir(root),
        &[format!("{CLAUDE_PACKAGE}@{CLAUDE_VERSION}")],
    )?;
    let bin = claude_bin_in(root);
    if bin.is_file() {
        Ok(())
    } else {
        let dir = claude_dir(root).join("node_modules");
        let found: Vec<String> = fs::read_dir(&dir)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        Err(format!(
            "bun add succeeded but {} is missing (node_modules has: {})",
            bin.display(),
            if found.is_empty() {
                "nothing".into()
            } else {
                found.join(", ")
            }
        ))
    }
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

    /// Network: `cargo test claude_adapter_installs_app_locally -- --ignored`
    #[test]
    #[ignore]
    fn claude_adapter_installs_app_locally() {
        let tmp = tempfile::tempdir().unwrap();
        install_claude_in(tmp.path()).unwrap();
        assert!(claude_bin_in(tmp.path()).is_file());
    }
}
