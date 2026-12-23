//! App-local install of the built-in Claude agent adapter:
//! `bun add --cwd …/isengard/agents/claude` — never global.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// npm package that speaks ACP on top of the Claude Agent SDK.
pub const CLAUDE_PACKAGE: &str = "@agentclientprotocol/claude-agent-acp";
/// Pinned on purpose; existing installs move to a new pin on the next agent
/// start ([`claude_needs_upgrade`]), unless the user updated past it from
/// Agent settings ([`claude_target_version`]). Its bundled Claude Code decides which
/// models the Model picker offers. Both sides speak ACP v1, so this can move
/// ahead of the `agent-client-protocol` crate — rerun the ignored
/// `claude_adapter_installs_app_locally` test after a bump.
pub const CLAUDE_VERSION: &str = "0.119.2";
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

/// Adapter version to run: the one the user updated to in Agent settings when
/// it is newer than the bundled pin, else the pin (a newer Isengard moves
/// users who never updated forward, and a stale choice never downgrades).
pub fn claude_target_version(settings: &crate::config::AgentSettings) -> String {
    settings
        .claude_version
        .as_deref()
        .filter(|v| crate::update::is_newer(v, CLAUDE_VERSION))
        .unwrap_or(CLAUDE_VERSION)
        .to_owned()
}

/// Installs `version` of the Claude adapter app-locally (blocking — run off the UI thread).
pub fn install_claude(version: &str) -> Result<(), String> {
    install_claude_in(&agents_root(), version)
}

/// Version of the app-local adapter on disk, if installed.
pub fn installed_claude_version() -> Option<String> {
    installed_claude_version_in(&agents_root())
}

/// Latest adapter version published on npm.
pub fn fetch_latest_claude_version() -> Result<String, String> {
    #[cfg(test)]
    if let Some(v) = TEST_LATEST_CLAUDE.lock().unwrap().clone() {
        return Ok(v);
    }
    let url = format!(
        "https://registry.npmjs.org/{}/latest",
        CLAUDE_PACKAGE.replace('/', "%2f")
    );
    let mut response = crate::update::agent(Some(crate::update::API_TIMEOUT))
        .get(&url)
        .header("Accept", "application/json")
        .call()
        .map_err(|e| format!("could not reach npm: {e}"))?;
    let body = response
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("reading npm response: {e}"))?;
    let json: serde_json::Value =
        serde_json::from_str(&body).map_err(|e| format!("bad npm response: {e}"))?;
    json.get("version")
        .and_then(|v| v.as_str())
        .map(str::to_owned)
        .ok_or_else(|| "npm response had no version".into())
}

/// UI tests stand in for npm with this canned version.
#[cfg(test)]
pub static TEST_LATEST_CLAUDE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// `version` from the installed adapter's own `package.json`.
fn installed_claude_version_in(root: &Path) -> Option<String> {
    let manifest = claude_dir(root)
        .join("node_modules")
        .join(CLAUDE_PACKAGE)
        .join("package.json");
    let json: serde_json::Value = serde_json::from_str(&fs::read_to_string(manifest).ok()?).ok()?;
    json.get("version")?.as_str().map(str::to_owned)
}

static UPGRADE_CHECKED: AtomicBool = AtomicBool::new(false);

/// True when an app-local adapter is installed but older than `target`
/// (see [`claude_target_version`]); a newer one the user chose is left alone.
/// Answers `true` at most once per process, so a failed upgrade (offline, …)
/// falls back to the old adapter instead of retrying on every start.
///
/// ponytail: only the first panel to start upgrades; panels starting during
/// that run the old adapter until they reconnect.
pub fn claude_needs_upgrade(target: &str) -> bool {
    !UPGRADE_CHECKED.swap(true, Ordering::Relaxed)
        && installed_claude_version_in(&agents_root())
            .is_some_and(|v| crate::update::is_newer(target, &v))
}

/// Installs `version` beside the current adapter, then swaps it in, so a failed
/// install leaves the working one untouched (blocking — run off the UI thread).
/// Also the way back: `CLAUDE_VERSION` here resets to the bundled pin.
pub fn upgrade_claude(version: &str) -> Result<(), String> {
    upgrade_claude_in(&agents_root(), version)
}

fn upgrade_claude_in(root: &Path, version: &str) -> Result<(), String> {
    let staging = root.join(".upgrade");
    let old = root.join(".old");
    let _ = fs::remove_dir_all(&staging);
    let _ = fs::remove_dir_all(&old);
    install_claude_in(&staging, version)?;
    let dir = claude_dir(root);
    // Windows refuses while an adapter is running from `dir`: keep the old one.
    fs::rename(&dir, &old).map_err(|e| format!("could not move the old adapter: {e}"))?;
    if let Err(e) = fs::rename(claude_dir(&staging), &dir) {
        let _ = fs::rename(&old, &dir);
        return Err(format!("could not move the new adapter in: {e}"));
    }
    let _ = fs::remove_dir_all(&old);
    let _ = fs::remove_dir_all(&staging);
    Ok(())
}

pub fn install_claude_in(root: &Path, version: &str) -> Result<(), String> {
    let specs = [format!("{CLAUDE_PACKAGE}@{version}")];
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

    /// Network + Claude login: `cargo test claude_adapter_installs_app_locally -- --ignored --nocapture`.
    /// Installs the pinned adapter, then talks ACP to it with our client and
    /// prints the Model choices it offers.
    #[test]
    #[ignore]
    fn claude_adapter_installs_app_locally() {
        let tmp = tempfile::tempdir().unwrap();
        install_claude_in(tmp.path(), CLAUDE_VERSION).unwrap();
        assert!(claude_bin_in(tmp.path()).is_file());
        assert_eq!(
            installed_claude_version_in(tmp.path()).as_deref(),
            Some(CLAUDE_VERSION)
        );

        let settings = crate::config::AgentSettings::default();
        let crate::acp::Resolved::Launch(launch) =
            crate::acp::registry::resolve_in(&settings, tmp.path(), None)
        else {
            panic!("app-local adapter not resolved");
        };
        let conn = crate::acp::AgentConnection::spawn(&launch, vec![tmp.path().to_path_buf()]);
        let deadline = std::time::Duration::from_secs(120);
        loop {
            match conn
                .events
                .recv_timeout(deadline)
                .expect("agent went quiet")
            {
                crate::acp::AgentEvent::Connected(_) => conn.open(crate::acp::SessionOpen::New),
                crate::acp::AgentEvent::SessionOpened { config_options, .. } => {
                    let dump = format!("{config_options:?}");
                    println!("{dump}");
                    assert!(dump.contains("opus"), "no Opus model offered");
                    break;
                }
                crate::acp::AgentEvent::AuthRequired(_) => panic!("not logged in to Claude"),
                crate::acp::AgentEvent::Closed(err) => panic!("agent closed: {err:?}"),
                crate::acp::AgentEvent::SessionOpenFailed { message, .. } => panic!("{message}"),
                _ => {}
            }
        }
    }

    /// Network: `cargo test claude_adapter_updates_and_resets -- --ignored --nocapture`.
    /// Installs the pin, swaps to another published release, then resets to the pin.
    #[test]
    #[ignore]
    fn claude_adapter_updates_and_resets() {
        let tmp = tempfile::tempdir().unwrap();
        install_claude_in(tmp.path(), CLAUDE_VERSION).unwrap();
        println!("npm latest {}", fetch_latest_claude_version().unwrap());
        // npm's latest may equal the pin; swap to a different real release so
        // the version visibly changes.
        let other = "0.119.3-preview.2";
        upgrade_claude_in(tmp.path(), other).unwrap();
        assert_eq!(
            installed_claude_version_in(tmp.path()).as_deref(),
            Some(other)
        );
        assert!(claude_bin_in(tmp.path()).is_file());
        upgrade_claude_in(tmp.path(), CLAUDE_VERSION).unwrap();
        assert_eq!(
            installed_claude_version_in(tmp.path()).as_deref(),
            Some(CLAUDE_VERSION)
        );
        assert!(claude_bin_in(tmp.path()).is_file());
        assert!(!tmp.path().join(".upgrade").exists() && !tmp.path().join(".old").exists());
    }

    #[test]
    fn target_version_is_the_pin_unless_the_user_went_newer() {
        let mut s = crate::config::AgentSettings::default();
        assert_eq!(claude_target_version(&s), CLAUDE_VERSION);
        s.claude_version = Some("0.0.1".into());
        assert_eq!(claude_target_version(&s), CLAUDE_VERSION);
        s.claude_version = Some("99.0.0".into());
        assert_eq!(claude_target_version(&s), "99.0.0");
        s.claude_version = Some("garbage".into());
        assert_eq!(claude_target_version(&s), CLAUDE_VERSION);
    }

    #[test]
    fn installed_version_reads_the_package_manifest() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(installed_claude_version_in(tmp.path()), None);
        let manifest = claude_bin_in(tmp.path())
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("package.json");
        fs::create_dir_all(manifest.parent().unwrap()).unwrap();
        fs::write(&manifest, r#"{"name":"x","version":"0.1.0"}"#).unwrap();
        assert_eq!(
            installed_claude_version_in(tmp.path()).as_deref(),
            Some("0.1.0")
        );
    }
}
