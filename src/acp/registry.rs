//! Which agent process to launch for a panel: the built-in Claude adapter, or
//! a custom `config.json` `agent.command` (tests / gemini / …), overlaid on the
//! global silent/subagent settings.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::acp::install::{CLAUDE_BIN, agents_root, claude_bin_in};
use crate::config::AgentSettings;

/// Display name until the agent reports its own `agentInfo.title`.
pub const CLAUDE_AGENT_NAME: &str = "Claude Agent";

/// Slot / `agent.command` value older builds wrote for the removed Cursor Agent.
const LEGACY_CURSOR_COMMAND: &str = "cursor-agent";

/// The built-in Claude adapter runs when `agent.command` is empty (or the
/// removed Cursor command); anything else is a custom agent.
pub fn is_builtin_claude(settings: &AgentSettings) -> bool {
    settings
        .command
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty() && *c != LEGACY_CURSOR_COMMAND)
        .is_none()
}

/// Overlay a workspace slot id onto global agent settings (silent / subagent kept).
/// Does not read or write `config.json` `agent.command` for Claude — that is
/// chosen per folder/workspace.
///
/// ponytail: a saved `cursor-agent` slot (removed integration) maps to Claude
/// so old sessions don't spawn it as a custom command; drop once nobody has
/// such a session left.
pub fn with_agent_slot(settings: &AgentSettings, slot: &str) -> AgentSettings {
    let mut next = settings.clone();
    match slot.trim() {
        "" | "claude" | LEGACY_CURSOR_COMMAND => next.command = None,
        other => next.command = Some(other.to_owned()),
    }
    next
}

/// Launch settings for a workspace: its remembered slot, else the global
/// `agent.command` (custom agent or Claude).
pub fn launch_for_workspace(global: &AgentSettings, remembered: Option<&str>) -> AgentSettings {
    let slot = remembered
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(global.command.as_deref().map(str::trim))
        .unwrap_or("");
    with_agent_slot(global, slot)
}

/// Slot id for chat isolation / panel cache (`claude`, a custom command, …).
pub fn agent_slot_id(settings: &AgentSettings) -> String {
    if is_builtin_claude(settings) {
        return "claude".into();
    }
    settings
        .command
        .as_deref()
        .map(str::trim)
        .unwrap_or("claude")
        .to_owned()
}

/// In-memory panel map key: workspace session key + agent slot.
pub fn panel_key(workspace_key: &str, settings: &AgentSettings) -> String {
    format!("{workspace_key}\x1e{}", agent_slot_id(settings))
}

/// Split [`panel_key`] into `(workspace_session_key, agent_slot)`.
pub fn split_panel_key(key: &str) -> Option<(&str, &str)> {
    key.split_once('\x1e')
}

/// A resolved agent command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentLaunch {
    pub command: PathBuf,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// The built-in Claude adapter: its sessions list the `opusplan` Model alias.
    pub claude: bool,
}

/// What to launch for these settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolved {
    Launch(AgentLaunch),
    /// Built-in Claude Agent is neither installed app-locally nor on `PATH`.
    ClaudeNotInstalled,
}

pub fn resolve(settings: &AgentSettings) -> Resolved {
    resolve_in(
        settings,
        &agents_root(),
        std::env::var_os("PATH").as_deref(),
    )
}

pub fn resolve_in(
    settings: &AgentSettings,
    agents_root: &Path,
    path_var: Option<&std::ffi::OsStr>,
) -> Resolved {
    if !is_builtin_claude(settings)
        && let Some(command) = settings.command.as_deref()
    {
        // Custom agent: spawn errors surface in the panel if it is missing.
        let command = find_on_path(command, path_var).unwrap_or_else(|| PathBuf::from(command));
        return Resolved::Launch(AgentLaunch {
            command,
            args: settings.args.clone(),
            env: settings.env.clone(),
            claude: false,
        });
    }
    let local = claude_bin_in(agents_root);
    let command = if local.is_file() {
        Some(local)
    } else {
        find_on_path(CLAUDE_BIN, path_var)
    };
    match command {
        Some(command) => {
            let mut env = BTreeMap::new();
            // Claude Code: default (and force) model for Agent/Explore/Plan subagents.
            if let Some(model) = settings
                .subagent_model
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && *s != "inherit")
            {
                env.insert("CLAUDE_CODE_SUBAGENT_MODEL".into(), model.to_owned());
                env.insert("CLAUDE_CODE_SUBAGENT_MODEL_FORCE".into(), "1".into());
            }
            // The adapter is a `#!/usr/bin/env node` script: run it on Bun.
            let (command, args) = crate::runtime::run_on_bun(command, Vec::new());
            Resolved::Launch(AgentLaunch {
                command,
                args,
                env,
                claude: true,
            })
        }
        None => Resolved::ClaudeNotInstalled,
    }
}

fn find_on_path(command: &str, path_var: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let path = Path::new(command);
    if path.is_absolute() || command.contains('/') || command.contains('\\') {
        return path.is_file().then(|| path.to_path_buf());
    }
    for dir in std::env::split_paths(path_var?) {
        let candidate = dir.join(command);
        if candidate.is_file() {
            return Some(candidate);
        }
        #[cfg(windows)]
        for ext in ["exe", "cmd"] {
            let candidate = dir.join(format!("{command}.{ext}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
    }

    #[test]
    fn claude_missing_everywhere_is_not_installed() {
        let tmp = tempfile::tempdir().unwrap();
        let empty = tmp.path().join("empty-path");
        assert_eq!(
            resolve_in(
                &AgentSettings::default(),
                tmp.path(),
                Some(empty.as_os_str())
            ),
            Resolved::ClaudeNotInstalled
        );
    }

    #[test]
    fn app_local_claude_wins_over_path() {
        let tmp = tempfile::tempdir().unwrap();
        let local = claude_bin_in(&tmp.path().join("agents"));
        touch(&local);
        let path_dir = tmp.path().join("bin");
        touch(&path_dir.join(CLAUDE_BIN));
        let Resolved::Launch(launch) = resolve_in(
            &AgentSettings::default(),
            &tmp.path().join("agents"),
            Some(path_dir.as_os_str()),
        ) else {
            panic!("expected a launch");
        };
        assert_eq!(launch.command, local);
    }

    #[test]
    fn claude_on_path_is_used_when_not_app_local() {
        let tmp = tempfile::tempdir().unwrap();
        let path_dir = tmp.path().join("bin");
        touch(&path_dir.join(CLAUDE_BIN));
        let Resolved::Launch(launch) = resolve_in(
            &AgentSettings::default(),
            tmp.path(),
            Some(path_dir.as_os_str()),
        ) else {
            panic!("expected a launch");
        };
        assert_eq!(launch.command, path_dir.join(CLAUDE_BIN));
    }

    #[test]
    fn custom_command_keeps_args_and_env_even_if_missing() {
        let tmp = tempfile::tempdir().unwrap();
        let settings = AgentSettings {
            command: Some("gemini".into()),
            args: vec!["--experimental-acp".into()],
            env: BTreeMap::from([("A".into(), "1".into())]),
            silent_model: None,
            subagent_model: None,
            failure_sound: true,
            claude_version: None,
        };
        let Resolved::Launch(launch) = resolve_in(&settings, tmp.path(), None) else {
            panic!("expected a launch");
        };
        assert_eq!(launch.command, PathBuf::from("gemini"));
        assert_eq!(launch.args, ["--experimental-acp"]);
        assert_eq!(launch.env.get("A").map(String::as_str), Some("1"));
        assert!(!launch.claude, "a custom agent is not the Claude adapter");
    }

    #[test]
    fn claude_launch_injects_subagent_model_env() {
        let tmp = tempfile::tempdir().unwrap();
        let local = claude_bin_in(&tmp.path().join("agents"));
        touch(&local);
        let settings = AgentSettings {
            subagent_model: Some("haiku".into()),
            ..AgentSettings::default()
        };
        let Resolved::Launch(launch) = resolve_in(&settings, &tmp.path().join("agents"), None)
        else {
            panic!("expected a launch");
        };
        assert_eq!(
            launch
                .env
                .get("CLAUDE_CODE_SUBAGENT_MODEL")
                .map(String::as_str),
            Some("haiku")
        );
        assert_eq!(
            launch
                .env
                .get("CLAUDE_CODE_SUBAGENT_MODEL_FORCE")
                .map(String::as_str),
            Some("1")
        );
        assert!(
            launch.claude,
            "the built-in adapter gets the Claude session settings"
        );
    }

    #[test]
    fn launch_for_workspace_resolves_slot_then_global() {
        let global = AgentSettings::default();
        assert!(is_builtin_claude(&launch_for_workspace(&global, None)));
        let custom = launch_for_workspace(&global, Some("gemini"));
        assert_eq!(custom.command.as_deref(), Some("gemini"));
        assert_eq!(agent_slot_id(&custom), "gemini");
        // A custom global command applies when the workspace remembers nothing.
        let global_custom = AgentSettings {
            command: Some("gemini".into()),
            ..AgentSettings::default()
        };
        let launched = launch_for_workspace(&global_custom, None);
        assert_eq!(launched.command.as_deref(), Some("gemini"));
        assert_eq!(agent_slot_id(&AgentSettings::default()), "claude");
    }

    #[test]
    fn removed_cursor_slot_falls_back_to_claude() {
        let legacy = AgentSettings {
            command: Some("cursor-agent".into()),
            args: vec!["--force".into(), "acp".into()],
            ..AgentSettings::default()
        };
        // Saved on the workspace session, or left in global config.
        for launched in [
            launch_for_workspace(&AgentSettings::default(), Some("cursor-agent")),
            launch_for_workspace(&legacy, None),
        ] {
            assert!(is_builtin_claude(&launched));
            assert_eq!(agent_slot_id(&launched), "claude");
        }
        // Even if such settings reach `resolve_in` unmapped, never spawn it.
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(
            resolve_in(&legacy, tmp.path(), Some(tmp.path().as_os_str())),
            Resolved::ClaudeNotInstalled
        );
    }
}
