use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const DEFAULT_EDITOR_FONT_SIZE: f32 = 14.0;
pub const MIN_FONT_SIZE: f32 = 9.0;
pub const MAX_FONT_SIZE: f32 = 32.0;
/// Default main window size (also the first-launch fallback).
pub const DEFAULT_WINDOW_WIDTH: f32 = 1280.0;
pub const DEFAULT_WINDOW_HEIGHT: f32 = 800.0;
pub const MIN_WINDOW_WIDTH: f32 = 640.0;
pub const MIN_WINDOW_HEIGHT: f32 = 400.0;
/// Default file-tree sidebar width in the main horizontal split.
pub const DEFAULT_SIDEBAR_WIDTH: f32 = 260.0;
/// Default integrated terminal height in the editor vertical split.
pub const DEFAULT_TERMINAL_HEIGHT: f32 = 200.0;
/// Default Agent panel width on the right of the window.
pub const DEFAULT_AGENT_WIDTH: f32 = 380.0;
/// Cap for each recent list (folders and workspaces).
pub const MAX_RECENT: usize = 8;
/// Cap for persisted workspace sessions (tabs + tree expand).
pub const MAX_SESSIONS: usize = 16;
/// Max bytes of unsaved buffer text stored per tab in `sessions`.
pub const MAX_SESSION_UNSAVED_BYTES: usize = 512 * 1024;

/// Cursor + scroll for one open text tab (images omit these / use defaults).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileViewState {
    pub cursor_line: u32,
    pub cursor_character: u32,
    pub scroll_x: f32,
    pub scroll_y: f32,
    /// Dirty / untitled buffer text (omitted when clean on-disk tabs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsaved_text: Option<String>,
    /// Save-dialog folder for an `untitled:` tab.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub untitled_save_dir: Option<PathBuf>,
}

/// Which left sidebar strip is selected (Explorer / Source Control / Search / SSH / Docker / Java).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SidebarPanel {
    #[default]
    Files,
    Search,
    Git,
    Ssh,
    Docker,
    Java,
}

/// Project Search fields (results are recomputed on restore).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchSessionState {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub pattern: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub replace: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub case_sensitive: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole_word: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub use_regex: bool,
}

impl SearchSessionState {
    pub fn is_empty(&self) -> bool {
        self.pattern.is_empty()
            && self.replace.is_empty()
            && !self.case_sensitive
            && !self.whole_word
            && !self.use_regex
    }
}

/// Source Control UI for one git root (draft + selection + commit-box floor).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GitRepoSession {
    pub root: PathBuf,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub message: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selected: Vec<String>,
    /// Commit box drag floor in px (`0` = auto height only).
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub message_floor_h: f32,
    /// Repo section folded to its header row.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub collapsed: bool,
}

fn is_zero_f32(v: &f32) -> bool {
    *v == 0.0
}

/// One open tab in a session. Plain path strings from older configs still load.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OpenFileEntry {
    Path(PathBuf),
    View {
        path: PathBuf,
        #[serde(flatten)]
        view: FileViewState,
    },
}

impl OpenFileEntry {
    pub fn path(&self) -> &Path {
        match self {
            Self::Path(path) | Self::View { path, .. } => path,
        }
    }

    pub fn view(&self) -> FileViewState {
        match self {
            Self::Path(_) => FileViewState::default(),
            Self::View { view, .. } => view.clone(),
        }
    }

    pub fn with_view(path: PathBuf, view: FileViewState) -> Self {
        Self::View { path, view }
    }
}

fn default_sidebar_width() -> f32 {
    DEFAULT_SIDEBAR_WIDTH
}

fn default_sidebar_visible() -> bool {
    true
}

/// Write `bytes` readable by the owner only (0600 on Unix): the file may hold
/// environment variable values, some of them secrets. Windows keeps the
/// per-user ACL of the profile directory.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write as _;
        use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        // `mode` only applies to a new file; fix a leftover temp file too.
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        file.write_all(bytes)
    }
    #[cfg(not(unix))]
    std::fs::write(path, bytes)
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

fn default_terminal_height() -> f32 {
    DEFAULT_TERMINAL_HEIGHT
}

/// Open tabs and expanded folders for one workspace / folder key.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceSession {
    pub open_files: Vec<OpenFileEntry>,
    pub active: Option<PathBuf>,
    pub expanded: Vec<PathBuf>,
    /// Integrated terminal tab cwds (shells are respawned on restore).
    pub terminal_cwds: Vec<PathBuf>,
    /// Index into `terminal_cwds` for the selected tab.
    pub terminal_active: usize,
    /// Whether the terminal panel was visible for this workspace.
    pub terminal_visible: bool,
    /// File-tree sidebar width (px) in `main-split`.
    #[serde(default = "default_sidebar_width")]
    pub sidebar_width: f32,
    /// Whether the file-tree sidebar is shown.
    #[serde(default = "default_sidebar_visible")]
    pub sidebar_visible: bool,
    /// Integrated terminal panel height (px) in `editor-term-split`.
    #[serde(default = "default_terminal_height")]
    pub terminal_height: f32,
    /// Whether the right-hand Agent panel was shown.
    pub agent_visible: bool,
    /// Agent panel width (px) in `agent-split`.
    #[serde(default = "default_agent_width")]
    pub agent_width: f32,
    /// Last agent used in this folder/workspace (`claude`, or a custom
    /// command). `None` → Claude. Not `config.json` `agent.command` — that
    /// stays for custom/test launches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// Agent chats for the default Claude slot (legacy flat fields). Other
    /// agents (e.g. `gemini`) live in [`Self::agent_slots`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub agent_chats: Vec<AgentChat>,
    /// Chat reopened when the panel connects (Claude slot).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_active: Option<String>,
    /// Composer Mode / Model / Effort / … last picked (Claude slot).
    #[serde(skip_serializing_if = "AgentPrefs::is_empty")]
    pub agent_prefs: AgentPrefs,
    /// Per-agent chat index (custom binaries, …).
    /// Key = slot id (`claude` lives in the legacy fields above).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub agent_slots: BTreeMap<String, AgentSlotSession>,
    /// Explorer / Source Control / Search strip selection.
    #[serde(default)]
    pub sidebar_panel: SidebarPanel,
    /// Project Search query + toggles (hit list is rebuilt on restore).
    #[serde(default, skip_serializing_if = "SearchSessionState::is_empty")]
    pub search: SearchSessionState,
    /// Commit drafts / selections / box height per git root.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub git_repos: Vec<GitRepoSession>,
    /// JDK home the user picked for this folder/workspace (`None` → auto).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub java_home: Option<PathBuf>,
    /// Saved Maven / Gradle run configurations.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub java_runs: Vec<RunConfig>,
    /// Services (group keys) that may run several instances at once.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub java_multi_services: Vec<String>,
    /// Services (group keys) left out of "Start all".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub java_skip_start_all: Vec<String>,
    /// Start-up options per service (key = service group key).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub java_service_options: BTreeMap<String, RunOptions>,
    /// Maven `-s` file for this folder/workspace (`None` → Maven's default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub java_maven_settings: Option<PathBuf>,
    /// Maven `-Dmaven.repo.local` for this folder/workspace (`None` → default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub java_maven_repo: Option<PathBuf>,
}

/// How one service is started (IntelliJ's run configuration fields).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunOptions {
    /// JVM flags, e.g. `-Xmx512m --add-opens=java.base/java.lang=ALL-UNNAMED`.
    pub vm_options: String,
    /// Arguments for `main`, e.g. `--debug`.
    pub program_args: String,
    /// Spring profiles, comma separated.
    pub profiles: String,
    /// Environment variables for this service; they override the global ones.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub env: Vec<crate::env_vars::EnvVar>,
}

impl RunOptions {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }
}

/// A named Maven / Gradle invocation, e.g. `dev` → `spring-boot:run -Dspring-boot.run.profiles=dev`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunConfig {
    pub name: String,
    /// Build root folder it runs in (must hold the `pom.xml` / `build.gradle`).
    pub root: PathBuf,
    /// Everything after `mvn` / `gradle`, split like a shell would.
    pub args: String,
}

/// JDKs are found on the user's machine, never installed by Isengard.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct JavaSettings {
    /// JDK homes added with Add JDK… (outside the folders we scan).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub homes: Vec<PathBuf>,
    /// jdtls heap cap (`-Xmx`), e.g. `512m` / `2g`. Absent → `1g`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jdtls_xmx: Option<String>,
    /// Environment variables every service starts with (per-service ones win).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub env: Vec<crate::env_vars::EnvVar>,
}

/// Agent composer choices re-applied to every chat the panel opens (new,
/// loaded, resumed). Keyed by ACP config option id; values the agent no longer
/// offers are skipped.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentPrefs {
    /// Legacy ACP `modes` id, for agents without a Mode config option.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub config: BTreeMap<String, AgentPrefValue>,
    /// Model in use before the OpusPlan Switch turned on — restored when it
    /// turns off (survives restarts).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_before_opusplan: Option<String>,
}

impl AgentPrefs {
    pub fn is_empty(&self) -> bool {
        self.mode.is_none() && self.config.is_empty() && self.model_before_opusplan.is_none()
    }
}

/// Select value id or boolean toggle (ACP `session/set_config_option`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AgentPrefValue {
    Bool(bool),
    Value(String),
}

/// Cap for remembered agent chats per folder/workspace.
pub const MAX_AGENT_CHATS: usize = 50;

/// Chats / active id / composer prefs for one agent process (`claude`,
/// `gemini`, …) inside a workspace session.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentSlotSession {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chats: Vec<AgentChat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<String>,
    #[serde(default, skip_serializing_if = "AgentPrefs::is_empty")]
    pub prefs: AgentPrefs,
}

/// One row in a persisted end-of-turn **N Files** card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentFileChange {
    pub path: PathBuf,
    pub added: u32,
    pub removed: u32,
    #[serde(default)]
    pub deleted: bool,
}

/// Files the agent touched in one user turn (restored after `session/load`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentFileChangesCard {
    /// 0-based index among `User` bubbles in the transcript.
    pub turn: u32,
    pub files: Vec<AgentFileChange>,
}

/// One agent chat (ACP session) in the per-workspace index.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentChat {
    /// ACP `sessionId`.
    pub id: String,
    pub title: String,
    /// Last prompt time, Unix seconds.
    pub updated: u64,
    /// End-of-turn file-change cards (ACP replay has no equivalent).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub file_changes: Vec<AgentFileChangesCard>,
}

fn default_agent_width() -> f32 {
    DEFAULT_AGENT_WIDTH
}

impl Default for WorkspaceSession {
    fn default() -> Self {
        Self {
            open_files: Vec::new(),
            active: None,
            expanded: Vec::new(),
            terminal_cwds: Vec::new(),
            terminal_active: 0,
            terminal_visible: false,
            sidebar_width: DEFAULT_SIDEBAR_WIDTH,
            sidebar_visible: true,
            terminal_height: DEFAULT_TERMINAL_HEIGHT,
            agent_visible: false,
            agent_width: DEFAULT_AGENT_WIDTH,
            agent: None,
            agent_chats: Vec::new(),
            agent_active: None,
            agent_prefs: AgentPrefs::default(),
            agent_slots: BTreeMap::new(),
            sidebar_panel: SidebarPanel::default(),
            search: SearchSessionState::default(),
            git_repos: Vec::new(),
            java_home: None,
            java_runs: Vec::new(),
            java_multi_services: Vec::new(),
            java_skip_start_all: Vec::new(),
            java_service_options: BTreeMap::new(),
            java_maven_settings: None,
            java_maven_repo: None,
        }
    }
}

impl WorkspaceSession {
    /// Slot id last used here (`claude`, `gemini`, …), including a
    /// one-shot infer from older sessions that only stored chats.
    pub fn remembered_agent(&self) -> Option<String> {
        if let Some(id) = self
            .agent
            .as_ref()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            return Some(id.to_owned());
        }
        if !self.agent_chats.is_empty() {
            return Some("claude".into());
        }
        self.agent_slots
            .iter()
            .find(|(_, slot)| !slot.chats.is_empty())
            .map(|(id, _)| id.clone())
    }

    /// Chats / active / prefs for one agent slot (`claude`, `gemini`, …).
    pub fn agent_slot(&self, slot: &str) -> AgentSlotSession {
        if let Some(saved) = self.agent_slots.get(slot) {
            return saved.clone();
        }
        if slot == "claude" {
            return AgentSlotSession {
                chats: self.agent_chats.clone(),
                active: self.agent_active.clone(),
                prefs: self.agent_prefs.clone(),
            };
        }
        AgentSlotSession::default()
    }

    /// Write one agent slot. Claude keeps the legacy flat fields so older
    /// builds still see the chat index.
    pub fn set_agent_slot(&mut self, slot: &str, state: AgentSlotSession) {
        if slot == "claude" {
            self.agent_chats = state.chats;
            self.agent_active = state.active;
            self.agent_prefs = state.prefs;
            self.agent_slots.remove("claude");
        } else {
            self.agent_slots.insert(slot.to_owned(), state);
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_tab_size() -> u32 {
    2
}

/// Per-language LSP overrides under `lsp.languages.<id>` (ids from
/// [`crate::lsp::registry::config_key`], e.g. `rust`, `python`, `typescript`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LspLanguageSettings {
    /// `false` disables this language. Omitted → on when a default server exists
    /// (or when `command` is set for a language without a built-in default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// Replace the built-in executable (app-local `lsp/bin` then `PATH`,
    /// unless absolute).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Replace the built-in argv (use `[]` for no args).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<String>>,
}

/// Language servers are not inside the app binary — Install downloads into
/// `data_dir/isengard/lsp/`, or point at PATH binaries (defaults are common
/// command names).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LspSettings {
    /// Master switch for all language servers.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Run `textDocument/formatting` before writing a disk-backed tab.
    #[serde(default = "default_true")]
    pub format_on_save: bool,
    /// Per-language enable / command / args overrides.
    #[serde(default)]
    pub languages: BTreeMap<String, LspLanguageSettings>,
    /// Process keys (usually binary names) the user has installed / used —
    /// shown in the status bar even when idle.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub known: Vec<String>,
}

impl Default for LspSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            format_on_save: true,
            languages: BTreeMap::new(),
            known: Vec::new(),
        }
    }
}

/// Update checking. Releases are looked up on GitHub at most once a day.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateSettings {
    /// Check for a newer release at startup (Isengard > Check for Updates…
    /// always works).
    #[serde(default = "default_true")]
    pub check: bool,
    /// Unix seconds of the last completed check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_check: Option<u64>,
    /// Version the user chose "Skip this version" for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped_version: Option<String>,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            check: true,
            last_check: None,
            skipped_version: None,
        }
    }
}

/// Global agent prefs for the Agent panel. The agent used in a folder is
/// **per workspace** (`WorkspaceSession.agent`), not `command` here. Use
/// `command` only for a custom ACP binary (tests / gemini / …); empty means
/// the built-in Claude adapter. The agent owns the model and login; Isengard
/// never stores API keys.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentSettings {
    /// Custom ACP executable (absolute or `PATH`), e.g. `"gemini"` with
    /// `args: ["--experimental-acp"]`. Not used for Claude, which is the
    /// default when this is empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// ACP Model option value id for silent jobs (Improve / chat title /
    /// Git Suggest). `None` → inherit the open chat’s model. Invalid / stale
    /// ids are ignored at prompt time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub silent_model: Option<String>,
    /// Default model for Claude Code subagents (`CLAUDE_CODE_SUBAGENT_MODEL`).
    /// `None` → Claude’s built-in order (Explore may use a different model).
    /// Also sets `CLAUDE_CODE_SUBAGENT_MODEL_FORCE=1` so Explore/Plan follow it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent_model: Option<String>,
    /// Play a sound when a command the agent runs fails (Agent settings).
    #[serde(default = "default_true")]
    pub failure_sound: bool,
    /// Claude adapter version the user updated to from Agent settings.
    /// `None` → the bundled pin; one older than the pin is ignored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_version: Option<String>,
}

impl Default for AgentSettings {
    fn default() -> Self {
        Self {
            command: None,
            args: Vec::new(),
            env: BTreeMap::new(),
            silent_model: None,
            subagent_model: None,
            failure_sound: true,
            claude_version: None,
        }
    }
}

/// User-facing settings, persisted as JSON in the platform config directory.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// Code editor font size in pixels.
    pub font_size: f32,
    /// Editor tab width (spaces). Overridable per workspace file.
    #[serde(default = "default_tab_size")]
    pub tab_size: u32,
    /// Tab width picked for one project (root folder → spaces); wins over
    /// `tab_size` for files under that root.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub project_tab_sizes: BTreeMap<String, u32>,
    /// Program new terminal tabs run (path or name on `PATH`). `None` → the
    /// system default (`$SHELL`; `ComSpec` on Windows). Services ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_shell: Option<String>,
    /// Extra `ssh` arguments last used per SSH Hosts alias (e.g.
    /// `-L 3308:localhost:3308`); only the "Connect with arguments" dialog
    /// reads it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub ssh_args: BTreeMap<String, String>,
    /// Draw a scrollbar in terminal tabs (applies to tabs opened afterwards).
    #[serde(default = "default_true")]
    pub terminal_scrollbar: bool,
    /// Play a sound when a command in a terminal tab fails (Terminal settings).
    #[serde(default = "default_true")]
    pub terminal_failure_sound: bool,
    /// Agent panel launch command — see [`AgentSettings`].
    #[serde(default)]
    pub agent: AgentSettings,
    /// Last Agent composer choices anywhere; seeds folders/workspaces that
    /// have none of their own yet.
    #[serde(default, skip_serializing_if = "AgentPrefs::is_empty")]
    pub agent_prefs: AgentPrefs,
    /// Language Server Protocol (IntelliSense) — see [`LspSettings`].
    #[serde(default)]
    pub lsp: LspSettings,
    /// Java tooling — see [`JavaSettings`].
    #[serde(default, skip_serializing_if = "is_default")]
    pub java: JavaSettings,
    /// Automatic update checks — see [`UpdateSettings`].
    #[serde(default)]
    pub updates: UpdateSettings,
    /// Last windowed (or restore-from-maximized) width in pixels.
    pub window_width: f32,
    /// Last windowed (or restore-from-maximized) height in pixels.
    pub window_height: f32,
    /// Last window origin X, if known (absent → center on open).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_x: Option<f32>,
    /// Last window origin Y, if known (absent → center on open).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_y: Option<f32>,
    /// Whether the window was maximized when last saved.
    #[serde(default)]
    pub window_maximized: bool,
    /// Most recently opened first.
    pub recent_folders: Vec<PathBuf>,
    /// `.isengard-workspace` files, most recently opened first.
    pub recent_workspaces: Vec<PathBuf>,
    /// Last tabs + tree + terminal layout, keyed by workspace session key.
    pub sessions: BTreeMap<String, WorkspaceSession>,
    /// What the file held when this process last read or wrote it; `save`
    /// merges against it so another process's changes are not overwritten.
    #[serde(skip)]
    pub(crate) disk_base: DiskBase,
}

/// Snapshot of the on-disk config. Never affects equality of [`AppConfig`].
#[derive(Debug, Clone, Default)]
pub(crate) struct DiskBase(Option<serde_json::Value>);

impl PartialEq for DiskBase {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// Three-way merge of one JSON object level: a key this process changed since
/// `base` wins, every other key takes the value now on disk.
fn merge_object(
    mine: &serde_json::Map<String, serde_json::Value>,
    base: &serde_json::Map<String, serde_json::Value>,
    disk: &serde_json::Map<String, serde_json::Value>,
) -> serde_json::Map<String, serde_json::Value> {
    let mut out = serde_json::Map::new();
    let keys: std::collections::BTreeSet<&String> =
        mine.keys().chain(base.keys()).chain(disk.keys()).collect();
    for key in keys {
        let pick = if mine.get(key) != base.get(key) {
            mine.get(key)
        } else {
            disk.get(key)
        };
        if let Some(value) = pick {
            out.insert(key.clone(), value.clone());
        }
    }
    out
}

/// Merge `mine` into `disk` relative to `base`; `sessions` is merged per key
/// so two windows on different folders both keep their session.
fn merge_config(
    mine: &serde_json::Value,
    base: &serde_json::Value,
    disk: &serde_json::Value,
) -> Option<serde_json::Value> {
    let (mine, base, disk) = (mine.as_object()?, base.as_object()?, disk.as_object()?);
    let mut out = merge_object(mine, base, disk);
    let level = |m: &serde_json::Map<String, serde_json::Value>| {
        m.get("sessions")
            .and_then(|v| v.as_object())
            .cloned()
            .unwrap_or_default()
    };
    let (m, b, d) = (level(mine), level(base), level(disk));
    out.insert(
        "sessions".into(),
        serde_json::Value::Object(merge_object(&m, &b, &d)),
    );
    Some(serde_json::Value::Object(out))
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            font_size: DEFAULT_EDITOR_FONT_SIZE,
            tab_size: default_tab_size(),
            project_tab_sizes: BTreeMap::new(),
            terminal_shell: None,
            ssh_args: BTreeMap::new(),
            terminal_scrollbar: true,
            terminal_failure_sound: true,
            agent: AgentSettings::default(),
            agent_prefs: AgentPrefs::default(),
            lsp: LspSettings::default(),
            java: JavaSettings::default(),
            updates: UpdateSettings::default(),
            window_width: DEFAULT_WINDOW_WIDTH,
            window_height: DEFAULT_WINDOW_HEIGHT,
            window_x: None,
            window_y: None,
            window_maximized: false,
            recent_folders: Vec::new(),
            recent_workspaces: Vec::new(),
            sessions: BTreeMap::new(),
            disk_base: DiskBase::default(),
        }
    }
}

impl AppConfig {
    /// `<config dir>/isengard/config.json`, e.g. `~/Library/Application Support/isengard/config.json`.
    pub fn default_path() -> Option<PathBuf> {
        // UI tests drive the real app; they must never read or overwrite the
        // user's config (load/save become defaults/no-ops).
        if cfg!(test) {
            return None;
        }
        dirs::config_dir().map(|dir| dir.join("isengard").join("config.json"))
    }

    pub fn load() -> Self {
        Self::default_path()
            .map(|p| Self::load_from(&p))
            .unwrap_or_default()
    }

    /// Loads settings, falling back to defaults if the file is missing or invalid.
    pub fn load_from(path: &Path) -> Self {
        let mut config = match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|err| {
                log::warn!("ignoring invalid config {}: {err}", path.display());
                Self::default()
            }),
            Err(_) => Self::default(),
        };
        config.disk_base = DiskBase(serde_json::to_value(&config).ok());
        config
    }

    pub fn save(&mut self) {
        if let Some(path) = Self::default_path()
            && let Err(err) = self.sync_to(&path)
        {
            log::warn!("failed to save config: {err:#}");
        }
    }

    /// Re-read the file and fold in what other Isengard processes saved.
    pub fn refresh_from_disk(&mut self) {
        if let Some(path) = Self::default_path()
            && let Err(err) = self.merge_disk(&path, false)
        {
            log::warn!("failed to refresh config: {err:#}");
        }
    }

    /// Save without erasing other processes' changes: under a file lock, merge
    /// what this process changed since it last read the file into what is on
    /// disk now, write that, and adopt it.
    pub fn sync_to(&mut self, path: &Path) -> anyhow::Result<()> {
        self.merge_disk(path, true)
    }

    fn merge_disk(&mut self, path: &Path, write: bool) -> anyhow::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path.with_extension("json.lock"))?;
        lock.lock()?;
        let mine = serde_json::to_value(&*self)?;
        let disk: Option<serde_json::Value> = std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok());
        let merged = match (&self.disk_base.0, &disk) {
            (Some(base), Some(disk)) => merge_config(&mine, base, disk),
            _ => None,
        };
        if let Some(merged) = merged {
            match serde_json::from_value::<AppConfig>(merged.clone()) {
                Ok(config) => {
                    *self = config;
                    self.disk_base = DiskBase(serde_json::to_value(&*self).ok());
                }
                Err(err) => log::warn!("config merge failed, keeping local copy: {err}"),
            }
        }
        if write {
            self.save_to(path)?;
            self.disk_base = DiskBase(serde_json::to_value(&*self).ok());
        }
        lock.unlock()?;
        Ok(())
    }

    pub fn save_to(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // Temp + rename so a forced quit mid-write cannot truncate the file.
        let tmp = path.with_extension("json.tmp");
        write_private(&tmp, &serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn change_font_size(&mut self, delta: f32) {
        self.font_size = (self.font_size + delta).clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
    }

    /// Clamp and store window geometry. Returns whether anything changed.
    pub fn set_window_geometry(
        &mut self,
        width: f32,
        height: f32,
        x: f32,
        y: f32,
        maximized: bool,
    ) -> bool {
        let width = width.max(MIN_WINDOW_WIDTH);
        let height = height.max(MIN_WINDOW_HEIGHT);
        let next_x = Some(x);
        let next_y = Some(y);
        if (self.window_width - width).abs() < 0.5
            && (self.window_height - height).abs() < 0.5
            && self.window_x == next_x
            && self.window_y == next_y
            && self.window_maximized == maximized
        {
            return false;
        }
        self.window_width = width;
        self.window_height = height;
        self.window_x = next_x;
        self.window_y = next_y;
        self.window_maximized = maximized;
        true
    }

    /// Size used when opening the main window (clamped).
    pub fn window_size(&self) -> (f32, f32) {
        (
            self.window_width.max(MIN_WINDOW_WIDTH),
            self.window_height.max(MIN_WINDOW_HEIGHT),
        )
    }

    pub fn add_recent_folder(&mut self, folder: &Path) {
        push_recent(&mut self.recent_folders, folder);
    }

    pub fn remove_recent_folder(&mut self, folder: &Path) {
        self.recent_folders.retain(|p| p != folder);
        self.remove_session_for_path(folder);
    }

    pub fn add_recent_workspace(&mut self, file: &Path) {
        push_recent(&mut self.recent_workspaces, file);
    }

    pub fn remove_recent_workspace(&mut self, file: &Path) {
        self.recent_workspaces.retain(|p| p != file);
        self.remove_session_for_path(file);
    }

    pub fn put_session(&mut self, key: String, session: WorkspaceSession) {
        if key.is_empty() {
            return;
        }
        self.sessions.insert(key.clone(), session);
        while self.sessions.len() > MAX_SESSIONS {
            let victim = self
                .sessions
                .keys()
                .filter(|k| *k != &key)
                .find(|k| {
                    let p = Path::new(k.as_str());
                    !self.recent_folders.iter().any(|f| f == p)
                        && !self.recent_workspaces.iter().any(|f| f == p)
                        && !k.starts_with("untitled:")
                })
                .cloned()
                .or_else(|| self.sessions.keys().find(|k| *k != &key).cloned());
            // ponytail: prefer evicting keys not in recent lists; never the one just written.
            if let Some(k) = victim {
                self.sessions.remove(&k);
            } else {
                break;
            }
        }
    }

    pub fn session(&self, key: &str) -> Option<&WorkspaceSession> {
        self.sessions.get(key)
    }

    fn remove_session_for_path(&mut self, path: &Path) {
        let key = path.to_string_lossy().into_owned();
        self.sessions.remove(&key);
    }
}

/// Moves `path` to the front of `list`, dropping the oldest beyond [`MAX_RECENT`].
fn push_recent(list: &mut Vec<PathBuf>, path: &Path) {
    list.retain(|p| p != path);
    list.insert(0, path.to_path_buf());
    list.truncate(MAX_RECENT);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_folders_are_deduped_and_capped() {
        let mut config = AppConfig::default();
        for i in 0..MAX_RECENT + 2 {
            config.add_recent_folder(Path::new(&format!("/p{i}")));
        }
        config.add_recent_folder(Path::new("/p3"));

        assert_eq!(config.recent_folders.len(), MAX_RECENT);
        assert_eq!(config.recent_folders[0], Path::new("/p3"));
        assert_eq!(
            config
                .recent_folders
                .iter()
                .filter(|p| *p == Path::new("/p3"))
                .count(),
            1
        );
        assert_eq!(
            config.recent_folders[1],
            Path::new(&format!("/p{}", MAX_RECENT + 1))
        );
    }

    #[test]
    fn recent_workspaces_are_tracked_separately() {
        let mut config = AppConfig::default();
        config.add_recent_folder(Path::new("/code/app"));
        config.add_recent_workspace(Path::new("/code/demo.isengard-workspace"));
        config.add_recent_workspace(Path::new("/code/other.isengard-workspace"));
        config.add_recent_workspace(Path::new("/code/demo.isengard-workspace"));
        assert_eq!(config.recent_folders, [PathBuf::from("/code/app")]);
        assert_eq!(
            config.recent_workspaces,
            [
                PathBuf::from("/code/demo.isengard-workspace"),
                PathBuf::from("/code/other.isengard-workspace")
            ]
        );
        config.remove_recent_workspace(Path::new("/code/other.isengard-workspace"));
        assert_eq!(config.recent_workspaces.len(), 1);
        assert!(
            !config
                .sessions
                .contains_key("/code/other.isengard-workspace")
        );
    }

    #[test]
    fn sessions_roundtrip_and_cap() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.json");
        let mut config = AppConfig::default();
        for i in 0..MAX_SESSIONS + 3 {
            config.put_session(
                format!("/extra/{i:02}"),
                WorkspaceSession {
                    open_files: vec![OpenFileEntry::Path(PathBuf::from(format!(
                        "/extra/{i:02}/f"
                    )))],
                    ..Default::default()
                },
            );
        }
        assert_eq!(config.sessions.len(), MAX_SESSIONS);
        config.put_session(
            "/code/app".into(),
            WorkspaceSession {
                open_files: vec![OpenFileEntry::with_view(
                    PathBuf::from("/code/app/main.rs"),
                    FileViewState {
                        cursor_line: 3,
                        cursor_character: 5,
                        scroll_x: 0.0,
                        scroll_y: -40.0,
                        ..Default::default()
                    },
                )],
                active: Some(PathBuf::from("/code/app/main.rs")),
                expanded: vec![PathBuf::from("/code/app/src")],
                ..Default::default()
            },
        );
        assert!(config.sessions.len() <= MAX_SESSIONS);
        assert!(config.session("/code/app").is_some());
        config.save_to(&path).unwrap();
        let loaded = AppConfig::load_from(&path);
        let entry = &loaded.session("/code/app").unwrap().open_files[0];
        assert_eq!(entry.path(), Path::new("/code/app/main.rs"));
        assert_eq!(entry.view().cursor_line, 3);
        assert_eq!(entry.view().scroll_y, -40.0);
    }

    fn chat(id: &str) -> AgentChat {
        AgentChat {
            id: id.into(),
            title: id.into(),
            updated: 1,
            ..Default::default()
        }
    }

    fn two_processes(path: &Path) -> (AppConfig, AppConfig) {
        let mut seed = AppConfig::default();
        seed.put_session("/x".into(), WorkspaceSession::default());
        seed.put_session("/y".into(), WorkspaceSession::default());
        seed.sync_to(path).unwrap();
        (AppConfig::load_from(path), AppConfig::load_from(path))
    }

    #[test]
    fn two_processes_keep_each_others_chats() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.json");
        let (mut a, mut b) = two_processes(&path);
        let mut x = a.session("/x").cloned().unwrap();
        x.agent_chats.push(chat("claude-chat"));
        x.set_agent_slot(
            "gemini",
            AgentSlotSession {
                chats: vec![chat("gemini-chat")],
                ..Default::default()
            },
        );
        x.open_files
            .push(OpenFileEntry::Path(PathBuf::from("/x/dirty.rs")));
        a.put_session("/x".into(), x);
        a.sync_to(&path).unwrap();
        // B never saw A's write; its stale /x must not win.
        let mut y = b.session("/y").cloned().unwrap();
        y.sidebar_width = 321.;
        b.put_session("/y".into(), y);
        b.font_size = 19.;
        b.sync_to(&path).unwrap();
        let loaded = AppConfig::load_from(&path);
        let x = loaded.session("/x").unwrap();
        assert_eq!(x.agent_chats[0].id, "claude-chat");
        assert_eq!(x.agent_slot("gemini").chats[0].id, "gemini-chat");
        assert_eq!(x.open_files.len(), 1);
        assert_eq!(loaded.session("/y").unwrap().sidebar_width, 321.);
        assert_eq!(loaded.font_size, 19.);
        // B adopted A's work too.
        assert_eq!(b.session("/x").unwrap().agent_chats[0].id, "claude-chat");
    }

    #[test]
    fn failure_sound_is_on_by_default_and_remembers_off() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        // An older config without the settings keeps the sound on.
        std::fs::write(
            &path,
            r#"{"font_size": 14.0, "agent": {"silent_model": "haiku"}}"#,
        )
        .unwrap();
        let config = AppConfig::load_from(&path);
        assert!(config.terminal_failure_sound);
        assert!(config.agent.failure_sound);
        assert!(AppConfig::default().terminal_failure_sound);
        assert!(AgentSettings::default().failure_sound);

        let mut config = config;
        config.terminal_failure_sound = false;
        config.agent.failure_sound = false;
        config.sync_to(&path).unwrap();
        let loaded = AppConfig::load_from(&path);
        assert!(!loaded.terminal_failure_sound);
        assert!(!loaded.agent.failure_sound);
    }

    #[test]
    fn terminal_shell_round_trips_and_is_omitted_when_unset() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.json");
        let mut config = AppConfig::default();
        config.sync_to(&path).unwrap();
        assert!(
            !std::fs::read_to_string(&path)
                .unwrap()
                .contains("terminal_shell")
        );
        config.terminal_shell = Some("/bin/zsh".into());
        config.sync_to(&path).unwrap();
        assert_eq!(
            AppConfig::load_from(&path).terminal_shell.as_deref(),
            Some("/bin/zsh")
        );
    }

    #[test]
    fn ssh_args_round_trip_and_are_omitted_when_empty() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.json");
        let mut config = AppConfig::default();
        config.sync_to(&path).unwrap();
        assert!(!std::fs::read_to_string(&path).unwrap().contains("ssh_args"));
        config
            .ssh_args
            .insert("royal5g".into(), "-L 3308:localhost:3308".into());
        config.sync_to(&path).unwrap();
        assert_eq!(
            AppConfig::load_from(&path)
                .ssh_args
                .get("royal5g")
                .map(String::as_str),
            Some("-L 3308:localhost:3308")
        );
    }

    #[test]
    fn stale_process_does_not_resurrect_removed_session() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.json");
        let (mut a, mut b) = two_processes(&path);
        a.sessions.remove("/x");
        a.sync_to(&path).unwrap();
        b.font_size = 18.;
        b.sync_to(&path).unwrap();
        let loaded = AppConfig::load_from(&path);
        assert!(loaded.session("/x").is_none());
        assert!(loaded.session("/y").is_some());
        assert_eq!(loaded.font_size, 18.);
    }

    #[test]
    fn refresh_picks_up_other_process_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.json");
        let (mut a, mut b) = two_processes(&path);
        let mut x = a.session("/x").cloned().unwrap();
        x.agent_chats.push(chat("late"));
        a.put_session("/x".into(), x);
        a.sync_to(&path).unwrap();
        b.merge_disk(&path, false).unwrap();
        assert_eq!(b.session("/x").unwrap().agent_chats[0].id, "late");
    }

    /// Run in two processes at once (see `docs/architecture.md`): each owns one
    /// session and saves 150 chats into it while the other does the same.
    /// `ISENGARD_XPROC_CFG=/tmp/x/config.json ISENGARD_XPROC_ROLE=a|b cargo test -- --ignored xproc_writer`
    #[test]
    #[ignore = "driven by two processes, see doc comment"]
    fn xproc_writer() {
        let (Ok(path), Ok(role)) = (
            std::env::var("ISENGARD_XPROC_CFG"),
            std::env::var("ISENGARD_XPROC_ROLE"),
        ) else {
            return;
        };
        let path = PathBuf::from(path);
        let mut config = AppConfig::load_from(&path);
        let key = format!("/proj-{role}");
        for n in 0..150 {
            let mut session = config.session(&key).cloned().unwrap_or_default();
            session.agent_chats.push(chat(&format!("{role}-{n}")));
            config.put_session(key.clone(), session);
            config.sync_to(&path).unwrap();
        }
    }

    #[test]
    fn lsp_settings_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.json");
        let mut config = AppConfig::default();
        config.lsp.languages.insert(
            "python".into(),
            LspLanguageSettings {
                enabled: Some(true),
                command: Some("pyright-langserver".into()),
                args: Some(vec!["--stdio".into()]),
            },
        );
        config.save_to(&path).unwrap();
        let loaded = AppConfig::load_from(&path);
        assert!(loaded.lsp.enabled);
        let py = loaded.lsp.languages.get("python").unwrap();
        assert_eq!(py.command.as_deref(), Some("pyright-langserver"));
        assert_eq!(py.args.as_ref().unwrap(), &["--stdio".to_string()]);
    }

    #[test]
    fn agent_settings_roundtrip_and_legacy_model_key() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.json");
        let mut config = AppConfig::default();
        config.agent.command = Some("gemini".into());
        config.agent.args = vec!["--experimental-acp".into()];
        config.agent.silent_model = Some("haiku".into());
        config.save_to(&path).unwrap();
        let loaded = AppConfig::load_from(&path);
        assert_eq!(loaded.agent, config.agent);
        assert_eq!(loaded.agent.silent_model.as_deref(), Some("haiku"));

        // Older configs carried an unused `model` key; it must not reset settings.
        std::fs::write(&path, r#"{"font_size":16.0,"model":"claude-sonnet-4-5"}"#).unwrap();
        let legacy = AppConfig::load_from(&path);
        assert_eq!(legacy.font_size, 16.0);
        assert_eq!(legacy.agent, AgentSettings::default());
    }

    #[test]
    fn config_without_java_session_fields_still_loads() {
        // A 0.2.10-era session has none of the Java keys: they must default.
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.json");
        std::fs::write(
            &path,
            r#"{"font_size":15.0,"sessions":{"/p":{"tabs":[],"sidebar_width":240.0}}}"#,
        )
        .unwrap();
        let loaded = AppConfig::load_from(&path);
        assert_eq!(loaded.font_size, 15.0);
        let s = &loaded.sessions["/p"];
        assert!(s.java_home.is_none() && s.java_maven_settings.is_none());
        assert!(s.java_service_options.is_empty() && s.java_multi_services.is_empty());
    }

    #[test]
    fn agent_prefs_roundtrip_global_and_per_session() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.json");
        let mut prefs = AgentPrefs {
            mode: Some("plan".into()),
            ..Default::default()
        };
        prefs
            .config
            .insert("model".into(), AgentPrefValue::Value("opus".into()));
        prefs
            .config
            .insert("fast".into(), AgentPrefValue::Bool(true));
        let mut config = AppConfig {
            agent_prefs: prefs.clone(),
            ..Default::default()
        };
        let session = WorkspaceSession {
            agent_prefs: prefs.clone(),
            ..Default::default()
        };
        config.put_session("/tmp/a".into(), session);
        config.save_to(&path).unwrap();
        let loaded = AppConfig::load_from(&path);
        assert_eq!(loaded.agent_prefs, prefs);
        assert_eq!(loaded.session("/tmp/a").unwrap().agent_prefs, prefs);
        // Empty prefs are omitted from the file.
        let json = serde_json::to_string(&WorkspaceSession::default()).unwrap();
        assert!(!json.contains("agent_prefs"));
    }

    #[test]
    fn session_without_agent_fields_uses_defaults() {
        let session: WorkspaceSession = serde_json::from_str(r#"{"open_files":[]}"#).unwrap();
        assert!(!session.agent_visible);
        assert_eq!(session.agent_width, DEFAULT_AGENT_WIDTH);
        assert_eq!(session.agent, None);
        assert!(session.remembered_agent().is_none());
        assert!(session.agent_chats.is_empty());
        assert_eq!(session.agent_active, None);
        assert!(session.agent_slots.is_empty());
        assert_eq!(session.sidebar_panel, SidebarPanel::Files);
        assert!(session.search.is_empty());
        assert!(session.git_repos.is_empty());
    }

    #[test]
    fn remembered_agent_infers_from_legacy_chats() {
        let mut session = WorkspaceSession::default();
        assert_eq!(session.remembered_agent(), None);
        session.agent_chats.push(AgentChat {
            id: "c1".into(),
            title: "hi".into(),
            updated: 1,
            file_changes: Vec::new(),
        });
        assert_eq!(session.remembered_agent().as_deref(), Some("claude"));
        session.agent = Some("gemini".into());
        assert_eq!(session.remembered_agent().as_deref(), Some("gemini"));
    }

    #[test]
    fn agent_slots_keep_claude_and_other_agent_chats_apart() {
        let mut session = WorkspaceSession::default();
        session.set_agent_slot(
            "claude",
            AgentSlotSession {
                chats: vec![AgentChat {
                    id: "c1".into(),
                    title: "Claude chat".into(),
                    updated: 1,
                    file_changes: Vec::new(),
                }],
                active: Some("c1".into()),
                prefs: AgentPrefs::default(),
            },
        );
        session.set_agent_slot(
            "gemini",
            AgentSlotSession {
                chats: vec![AgentChat {
                    id: "k1".into(),
                    title: "Gemini chat".into(),
                    updated: 2,
                    file_changes: Vec::new(),
                }],
                active: Some("k1".into()),
                prefs: AgentPrefs::default(),
            },
        );
        assert_eq!(session.agent_chats[0].id, "c1");
        assert!(!session.agent_slots.contains_key("claude"));
        assert_eq!(session.agent_slot("gemini").chats[0].title, "Gemini chat");
        assert_eq!(session.agent_slot("claude").chats[0].title, "Claude chat");
    }

    #[test]
    fn session_sidebar_search_git_unsaved_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.json");
        let mut config = AppConfig::default();
        config.put_session(
            "/code/app".into(),
            WorkspaceSession {
                sidebar_panel: SidebarPanel::Git,
                search: SearchSessionState {
                    pattern: "foo".into(),
                    case_sensitive: true,
                    ..Default::default()
                },
                git_repos: vec![GitRepoSession {
                    root: PathBuf::from("/code/app"),
                    message: "wip".into(),
                    selected: vec!["a.rs".into()],
                    message_floor_h: 120.0,
                    collapsed: true,
                }],
                open_files: vec![OpenFileEntry::with_view(
                    PathBuf::from("/code/app/a.rs"),
                    FileViewState {
                        unsaved_text: Some("edited".into()),
                        untitled_save_dir: None,
                        ..Default::default()
                    },
                )],
                ..Default::default()
            },
        );
        config.save_to(&path).unwrap();
        let session = AppConfig::load_from(&path)
            .session("/code/app")
            .unwrap()
            .clone();
        assert_eq!(session.sidebar_panel, SidebarPanel::Git);
        assert_eq!(session.search.pattern, "foo");
        assert!(session.search.case_sensitive);
        assert_eq!(session.git_repos[0].message, "wip");
        assert_eq!(
            session.open_files[0].view().unsaved_text.as_deref(),
            Some("edited")
        );
    }

    #[test]
    fn agent_chats_roundtrip_per_session() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.json");
        let mut config = AppConfig::default();
        config.put_session(
            "/code/app".into(),
            WorkspaceSession {
                agent_chats: vec![AgentChat {
                    id: "s1".into(),
                    title: "Fix the build".into(),
                    updated: 1_700_000_000,
                    file_changes: vec![AgentFileChangesCard {
                        turn: 0,
                        files: vec![AgentFileChange {
                            path: PathBuf::from("/code/app/src/main.rs"),
                            added: 2,
                            removed: 1,
                            deleted: false,
                        }],
                    }],
                }],
                agent_active: Some("s1".into()),
                ..Default::default()
            },
        );
        config.save_to(&path).unwrap();
        let loaded = AppConfig::load_from(&path);
        let session = loaded.session("/code/app").unwrap();
        assert_eq!(session.agent_chats[0].title, "Fix the build");
        assert_eq!(session.agent_active.as_deref(), Some("s1"));
        assert_eq!(session.agent_chats[0].file_changes[0].files[0].added, 2);
    }

    #[test]
    fn agent_chat_without_file_changes_still_loads() {
        let chat: AgentChat =
            serde_json::from_str(r#"{"id":"s1","title":"Hi","updated":1}"#).unwrap();
        assert!(chat.file_changes.is_empty());
    }

    #[test]
    fn open_file_entry_accepts_legacy_path_string() {
        let json = r#"{"open_files":["/a/b.rs"],"active":"/a/b.rs","expanded":[]}"#;
        let session: WorkspaceSession = serde_json::from_str(json).unwrap();
        assert_eq!(session.open_files[0].path(), Path::new("/a/b.rs"));
        assert_eq!(session.open_files[0].view(), FileViewState::default());
    }

    #[test]
    fn remove_recent_drops_session() {
        let mut config = AppConfig::default();
        config.add_recent_folder(Path::new("/code/app"));
        config.put_session("/code/app".into(), WorkspaceSession::default());
        config.remove_recent_folder(Path::new("/code/app"));
        assert!(config.session("/code/app").is_none());
    }

    #[test]
    fn save_and_load_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("nested/config.json");
        let mut config = AppConfig::default();
        config.add_recent_folder(Path::new("/code/app"));
        config.save_to(&path).unwrap();
        assert_eq!(AppConfig::load_from(&path), config);
    }

    #[test]
    fn window_geometry_persists_and_legacy_defaults() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.json");
        let mut config = AppConfig::default();
        assert!(config.set_window_geometry(1600., 900., 12., 34., true));
        assert!(!config.set_window_geometry(1600., 900., 12., 34., true));
        config.save_to(&path).unwrap();
        let loaded = AppConfig::load_from(&path);
        assert_eq!(loaded.window_width, 1600.);
        assert_eq!(loaded.window_height, 900.);
        assert_eq!(loaded.window_x, Some(12.));
        assert_eq!(loaded.window_y, Some(34.));
        assert!(loaded.window_maximized);

        // Older configs without window_* fields still load.
        std::fs::write(&path, r#"{"font_size":14.0,"model":"x"}"#).unwrap();
        let legacy = AppConfig::load_from(&path);
        assert_eq!(legacy.window_width, DEFAULT_WINDOW_WIDTH);
        assert_eq!(legacy.window_height, DEFAULT_WINDOW_HEIGHT);
        assert!(!legacy.window_maximized);
    }

    #[test]
    fn java_session_options_survive_a_save_and_reload() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.json");
        let mut config = AppConfig::default();
        let mut session = WorkspaceSession::default();
        session.java_service_options.insert(
            "service:/p/A.java".into(),
            RunOptions {
                vm_options: "-Xmx512m".into(),
                profiles: "dev".into(),
                ..Default::default()
            },
        );
        session.java_maven_repo = Some("/m/repo".into());
        config.put_session("/p".into(), session);
        config.save_to(&path).unwrap();
        let back = AppConfig::load_from(&path);
        let s = back.session("/p").unwrap();
        assert_eq!(s.java_service_options["service:/p/A.java"].profiles, "dev");
        assert_eq!(s.java_maven_repo.as_deref(), Some(Path::new("/m/repo")));
    }

    #[test]
    fn env_vars_round_trip_and_the_file_is_owner_only() {
        use crate::env_vars::EnvVar;
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.json");
        let mut config = AppConfig::default();
        config.java.env = vec![EnvVar::new("NACOS_PASSWORD", "s3cret")];
        let mut session = WorkspaceSession::default();
        session.java_service_options.insert(
            "service:/p/A.java".into(),
            RunOptions {
                env: vec![EnvVar::new("NACOS_ADDR", "http://h:1")],
                ..Default::default()
            },
        );
        config.put_session("/p".into(), session);
        // Loose permissions from an older file are tightened by the next save.
        std::fs::write(&path, "{}").unwrap();
        config.save_to(&path).unwrap();
        let back = AppConfig::load_from(&path);
        assert_eq!(back.java.env, config.java.env);
        let opts = &back.session("/p").unwrap().java_service_options["service:/p/A.java"];
        assert_eq!(opts.env[0].value, "http://h:1");
        assert!(!opts.is_empty());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // Debug output (what a log line would print) hides the secret.
        assert!(!format!("{config:?}").contains("s3cret"));
    }

    #[test]
    fn invalid_or_missing_file_gives_defaults() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.json");
        assert_eq!(AppConfig::load_from(&path), AppConfig::default());
        std::fs::write(&path, "not json").unwrap();
        assert_eq!(AppConfig::load_from(&path), AppConfig::default());
    }
}
