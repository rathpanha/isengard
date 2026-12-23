//! Agent Client Protocol host: run external coding agents (Claude Agent by
//! default) as subprocesses speaking JSON-RPC over stdio — like LSP, but for
//! agents. The agent owns the model and login; Isengard answers its file and
//! permission requests. UI lives in `crate::agent`.

mod client;
mod files;
mod install;
mod registry;
#[cfg(test)]
pub mod testing;

pub use agent_client_protocol::schema::v1 as schema;
pub use client::{
    AgentConnection, AgentEvent, AgentInfo, FileRead, FileWrite, LoginMethod, PermissionAsk,
    SessionOpen, SilentConfigValue,
};
pub use files::slice_lines;
pub use install::{claude_needs_upgrade, install_claude, upgrade_claude};
pub use registry::{
    AgentLaunch, CLAUDE_AGENT_NAME, Resolved, agent_slot_id, is_builtin_claude,
    launch_for_workspace, panel_key, resolve, split_panel_key,
};
