//! Window content entity (`IsengardApp`) and its action handlers / layout.
//!
//! One GPUI entity still owns the workspace state; the former monolith `app.rs` is
//! split into child modules that `impl IsengardApp` (private fields stay visible to
//! descendants). Add methods next to their concern — not back into this file.
//!
//! | Module | Responsibility |
//! | --- | --- |
//! | `actions` | Action types, key bindings, menu → app bridge |
//! | `agent` | Right Agent panel: toggle, file/login requests from the agent |
//! | `tab` | `EditorTab` / `TabBody` / diff kind |
//! | `workspace` | Open/switch/persist workspace, recents, titles |
//! | `session` | Session + window geometry restore/persist |
//! | `files` | Open/save/close tabs, untitled, font/preview |
//! | `tree` | Inline create/rename/delete in the file tree |
//! | `lsp` | LSP attach, install/remove UI, event pump |
//! | `search` | Project search/replace + selection soft-highlight |
//! | `git` | Source Control diff/conflict tabs |
//! | `terminal` / `terminal_cwd` | Bottom PTY panel + cwd picker |
//! | `chrome` | Sidebar toggle, About, config, quit |
//! | `update` | Update check, download dialogs, restart / install command |
//! | `render` | Title/sidebar/editor/status-bar paint + `Render` |
//! | `welcome` | Welcome screen (start actions + recents) |

mod actions;
mod agent;
mod bun;
mod chrome;
mod docker_panel;
mod env_editor;
mod files;
mod git;
mod java;
mod java_panel;
mod java_project;
mod lsp;
mod quick_fix;
mod render;
mod screenshot;
mod search;
mod session;
mod ssh;
mod tab;
mod terminal;
mod terminal_cwd;
mod tray;
mod tree;
#[cfg(test)]
mod ui_tests;
mod update;
mod usage;
pub(crate) use usage::trim_heap_soon;
mod watch;
mod welcome;
mod workspace;

// `use super::*` in children only sees `pub` items — re-export deps + sibling types.
pub(super) use std::cell::Cell;
pub(super) use std::collections::HashMap;
pub(super) use std::path::{Path, PathBuf};
pub(super) use std::rc::Rc;
pub(super) use std::sync::Arc;
pub(super) use std::sync::atomic::{AtomicBool, Ordering};
pub(super) use std::time::Duration;

pub(super) use gpui_kit::assets::IconName as LucideIcon;
pub(super) use gpui_kit::component::{
    ActiveTheme as _, IconName, Selectable as _, Sizable as _, TitleBar, WindowExt as _,
    button::{Button, ButtonGroup, ButtonVariants as _},
    dialog::DialogFooter,
    frame_radius, h_flex,
    input::{
        Editor, EditorState, Input, InputEvent, InputState, Position, RangeDecoration,
        RangeDecorationCollection, RangeDecorationStyle, Rope, RopeExt as _, TabSize,
    },
    list::ListItem,
    menu::{AppMenuBar, ContextMenuExt as _},
    popover::{Popover, PopoverState},
    resizable::{ResizableState, h_resizable, resizable_panel, v_resizable},
    scroll::ScrollableElement as _,
    status_bar::StatusBar,
    tab::Tab,
    text::TextView,
    tree::TreeEvent,
    v_flex,
};
pub(super) use gpui_kit::{prelude::FluentBuilder as _, *};
pub(super) use serde::Deserialize;

pub(super) use crate::agent::{AgentPanel, AgentPanelEvent};
pub(super) use crate::config::{
    AppConfig, DEFAULT_AGENT_WIDTH, DEFAULT_EDITOR_FONT_SIZE, DEFAULT_SIDEBAR_WIDTH,
    DEFAULT_TERMINAL_HEIGHT, FileViewState, MAX_SESSION_UNSAVED_BYTES, OpenFileEntry, SidebarPanel,
    WorkspaceSession,
};
pub(super) use crate::editor::document;
pub(super) use crate::editor::language::Language;
pub(super) use crate::editor::selection_matches;
pub(super) use crate::editor::tabs::{self as tab_order, TabList};
pub(super) use crate::file_tree::tree_icon;
pub(super) use crate::git::{
    ConflictHunk, ConflictSide, GitPanel, GitPanelEvent, HunkSide, OverviewMark, RepoStatus,
    apply_hunk_choices, change_at_path, conflict_file_sides, conflict_hunks, conflict_hunks_cached,
    diff_view, file_sides, line_highlight_ranges, load_workspace_status,
};
pub(super) use crate::lsp::{
    AttachOutcome, CatalogServer, LspClient, LspEvent, LspHost, MissingServerOffer,
    ServerDisplayStatus, install_tab_accepts_completion, is_app_local, recipe_for_command,
    run_install, run_uninstall,
};
pub(super) use crate::menus;
pub(super) use crate::search::{
    SearchMatch, SearchPanel, SearchPanelEvent, SearchQuery, apply_replace, run_search,
};
pub(super) use crate::terminal::TerminalPanel;
pub(super) use crate::theme;
pub(super) use crate::ui::components::{
    center_dialog, notify_error, notify_success, notify_warning, panel_card,
};
pub(super) use crate::ui::file_tree::{
    ClearMarks, CopyPath, CutPath, DeletePath, FileTreePanel, MovePath, NewFileIn, NewFolderIn,
    PastePath, RemoveWorkspaceFolder, RenamePath, ReorderRoot, RevealPath, ToggleDir, ToggleMark,
    TreeEditTarget,
};
pub(super) use crate::ui::tab_drag::{EditorTabDrag, TabDragPreview};
pub(super) use crate::workspace::{WORKSPACE_EXTENSION, Workspace};

use tab::EditorTab;

/// Callback after a single tab save (path may change when materializing untitled).
pub(super) type AfterSave =
    Rc<dyn Fn(&mut IsengardApp, PathBuf, &mut Window, &mut Context<IsengardApp>)>;
/// Write failed after the user picked a path for an untitled tab (Save All queue).
pub(super) type AfterSaveFail =
    Rc<dyn Fn(&mut IsengardApp, anyhow::Error, &mut Window, &mut Context<IsengardApp>)>;
/// Callback after Save All / a save queue finishes.
pub(super) type AfterSaveAll = Rc<dyn Fn(&mut IsengardApp, &mut Window, &mut Context<IsengardApp>)>;

/// Brings `window` in front of other apps. macOS `activate_window` only orders the
/// window front inside an inactive app, so the app has to be activated too.
/// `token` is the tray click's Wayland activation token, when there is one.
pub(super) fn raise_window(window: &mut Window, token: Option<&str>, cx: &mut App) {
    cx.activate(true);
    crate::notify::raise(window, token);
}

// Action types live in `actions` but must stay at `crate::app::*` for menus/UI.
pub use actions::init;
pub use actions::{
    About, AddFolderToWorkspace, AddSelectionToAgent, CheckForUpdates, ChooseTerminalShell,
    CloseAllTabs, CloseOtherTabs, CloseTab, CloseTabAt, CloseWorkspace, CopySelectedTreeItem,
    CutSelectedTreeItem, DecreaseFontSize, DeleteSelectedTreeItem, FindInFiles, FormatDocument,
    IncreaseFontSize, NewAgentChat, NewFile, NewTerminal, NewWindow, NewWorkspace, NextTab,
    OpenFile, OpenFolder, OpenWorkspace, PasteIntoTreeSelection, PrevTab, Quit,
    RenameSelectedTreeItem, RenameSymbol, ResetFontSize, RunQuickFix, Save, SaveAll, SaveAs,
    SaveWorkspaceAs, ShowDocker, ShowFileTree, ShowGit, ShowJava, ShowQuickFixes, ShowSsh,
    TerminalTabsChanged, ToggleAgentPanel, TogglePreview, ToggleSidebar, ToggleTerminal,
};
pub use screenshot::screenshot_ready_alert;
pub use tray::{open_screenshot_on_active, run_tray_command_on_active};

#[derive(Clone, Copy)]
pub(super) struct WindowGeometrySnapshot {
    width: f32,
    height: f32,
    x: f32,
    y: f32,
    maximized: bool,
    fullscreen: bool,
}

pub(super) fn window_geometry_snapshot(window: &Window) -> WindowGeometrySnapshot {
    let wb = window.window_bounds();
    let bounds = wb.get_bounds();
    WindowGeometrySnapshot {
        width: bounds.size.width.into(),
        height: bounds.size.height.into(),
        x: bounds.origin.x.into(),
        y: bounds.origin.y.into(),
        maximized: matches!(wb, WindowBounds::Maximized(_)),
        fullscreen: matches!(wb, WindowBounds::Fullscreen(_)),
    }
}

/// Active inline name edit in the file tree (Enter/Blur commits, Escape cancels).
pub(super) struct TreeInlineEdit {
    target: crate::ui::file_tree::TreeEditTarget,
    input: Entity<InputState>,
    _events: Subscription,
    _keys: Subscription,
}

/// What to switch the window to once the user has confirmed leaving the
/// current workspace (VS Code closes all editors when switching).
#[derive(Clone)]
pub(super) enum Switch {
    Folder(PathBuf),
    Workspace(Workspace),
    Close,
}

/// After a successful "Save Workspace As…" during leave/quit.
#[derive(Clone)]
pub(super) enum AfterWorkspaceSave {
    /// Menu Save Workspace As — stay put.
    None,
    /// Switching / closing: continue with unsaved-file confirm then switch.
    Switch(Switch),
    /// Quit: continue with unsaved-file confirm then quit.
    ContinueQuit,
}

/// Which view fills the left sidebar (same panel width).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SidebarView {
    Files,
    Search,
    Git,
    Ssh,
    Docker,
    Java,
}

impl From<SidebarView> for SidebarPanel {
    fn from(view: SidebarView) -> Self {
        match view {
            SidebarView::Files => Self::Files,
            SidebarView::Search => Self::Search,
            SidebarView::Git => Self::Git,
            SidebarView::Ssh => Self::Ssh,
            SidebarView::Docker => Self::Docker,
            SidebarView::Java => Self::Java,
        }
    }
}

impl From<SidebarPanel> for SidebarView {
    fn from(panel: SidebarPanel) -> Self {
        match panel {
            SidebarPanel::Files => Self::Files,
            SidebarPanel::Search => Self::Search,
            SidebarPanel::Git => Self::Git,
            SidebarPanel::Ssh => Self::Ssh,
            SidebarPanel::Docker => Self::Docker,
            SidebarPanel::Java => Self::Java,
        }
    }
}

pub struct IsengardApp {
    config: AppConfig,
    focus_handle: FocusHandle,
    /// The open folders; the file tree mirrors `workspace.folders()`.
    workspace: Workspace,
    file_tree: FileTreePanel,
    search: Entity<SearchPanel>,
    git: Entity<GitPanel>,
    sidebar_view: SidebarView,
    /// Aliases from `~/.ssh/config`, reloaded when the SSH strip is shown.
    ssh_hosts: Vec<crate::ssh_hosts::SshHost>,
    /// The sidebar's Docker view.
    docker: docker_panel::DockerView,
    /// Running containers in the RAM / CPU readout.
    container_rows: Vec<crate::resources::Row>,
    /// Bumps on each query change so stale background searches are ignored.
    search_generation: u64,
    /// Flipped to abort an in-flight `run_search` when a newer query arrives.
    search_cancel: Arc<AtomicBool>,
    /// Fill decorations for project-search hits in the active preview editor.
    /// Dropping the handle does not clear them — we `dispose` on replace.
    search_hit_decorations: Option<RangeDecorationCollection>,
    /// Soft fills for other occurrences of the current selection (per editor).
    selection_match_decorations: HashMap<EntityId, RangeDecorationCollection>,
    /// Coalesce / debounce selection-match refreshes (observe + drag fire often).
    selection_match_gen: u64,
    /// Last selection range we scheduled matches for (skip scroll/blink no-ops).
    selection_match_last_range: HashMap<EntityId, std::ops::Range<usize>>,
    /// Last cursor shown in the status bar (skip app re-render on scroll/blink).
    status_bar_cursor: Option<(u32, u32)>,
    /// Language-server quick fixes for the cursor line (right-click menu + `Alt+Enter`).
    quick_fixes: quick_fix::QuickFixes,
    /// Controlled LSP catalog popover — install/remove must close it or focus
    /// dies on the ephemeral trigger and File > Close Folder stops working.
    lsp_catalog_open: bool,
    /// RAM / CPU popover open (same reason as `lsp_catalog_open`).
    usage_open: bool,
    /// Window focus, kept for background work that can slow down when unseen.
    window_active: bool,
    /// Last SVG preview image (keyed by path + text), so repaints reuse it.
    svg_preview: std::cell::RefCell<Option<(u64, Arc<Image>)>>,
    /// Newest `repaint_lsp_status_later` call; older timers stay silent.
    lsp_repaint_gen: std::cell::Cell<u64>,
    /// Latest RAM / CPU sample of the editor and what it started.
    usage: crate::resources::Usage,
    /// Installed JDKs (scanned lazily on the first Java context; Re-scan refreshes).
    jdks: Vec<crate::jdk::Jdk>,
    jdks_scanned: bool,
    /// The folders hold a Maven / Gradle build (recomputed on workspace change).
    java_project: bool,
    /// A build file in the workspace mentions Lombok: jdtls needs its agent.
    java_lombok: bool,
    /// The Lombok download offer was shown this run.
    java_lombok_offered: bool,
    /// Maven / Gradle builds in the workspace roots (the Java view).
    java_builds: Vec<crate::java_tasks::Build>,
    /// Folded sections of the sidebar's Java view (open by default).
    java_folded: std::collections::HashSet<&'static str>,
    /// Footer tab-size popover is open.
    indent_menu_open: bool,
    /// Every runnable `main` class in the workspace (the Java view's Services list).
    java_services: Vec<crate::java_tasks::Service>,
    /// Bumps per scan so a slow, stale scan is dropped.
    java_services_gen: u64,
    /// Saved run configurations of this workspace (`sessions.*.java_runs`).
    java_runs: Vec<crate::config::RunConfig>,
    /// Services ticked "Allow multiple instances" (`sessions.*.java_multi_services`).
    java_multi_services: std::collections::HashSet<String>,
    /// Services unticked "Include in Start all" (`sessions.*.java_skip_start_all`).
    java_skip_start_all: std::collections::HashSet<String>,
    /// Per-service VM options / arguments / profiles (`sessions.*.java_service_options`).
    java_service_options: std::collections::BTreeMap<String, crate::config::RunOptions>,
    /// Maven user settings file / local repository (`sessions.*.java_maven_*`).
    java_maven: crate::java_tasks::MavenOptions,
    /// Service / task groups whose instance list is open in the Java view.
    java_expanded: std::collections::HashSet<String>,
    /// Launches that have no tab yet (tool probe running), per group key.
    java_launching: HashMap<String, usize>,
    /// Services waiting for the shared build of their Maven reactor (by root).
    java_reactors: HashMap<PathBuf, java::ReactorQueue>,
    /// Fingerprint of the environment each service was last started with.
    java_started_env: HashMap<String, u64>,
    /// JDK home chosen for this workspace (`None` → newest / `JAVA_HOME`).
    java_home: Option<PathBuf>,
    jdk_picker_open: bool,
    screenshot: screenshot::ScreenshotState,
    /// The "no JDK" dialog was already shown this run.
    jdk_missing_shown: bool,
    /// Told the user once that only JDKs older than jdtls' minimum exist.
    jdtls_old_jdk_warned: bool,
    tabs: TabList<EditorTab>,
    app_menu_bar: Entity<AppMenuBar>,
    /// Bottom integrated terminal (lazy; created on first show).
    terminal: Entity<TerminalPanel>,
    /// Per-workspace layout (restored from [`WorkspaceSession`]).
    sidebar_width: f32,
    sidebar_visible: bool,
    terminal_height: f32,
    /// Agent panel of the open folder/workspace (connects lazily on first show).
    agent: Option<Entity<AgentPanel>>,
    /// Every folder/workspace's panel by session key, so a background agent
    /// can finish its turn and a returning workspace finds its transcript.
    agents: HashMap<String, (Entity<AgentPanel>, Subscription)>,
    agent_visible: bool,
    agent_width: f32,
    /// Git Suggest picked while the agent was not Ready — run once
    /// [`sync_git_agent_ready`] sees `can_suggest_commit`.
    pending_commit_suggest: Option<(PathBuf, Vec<String>)>,
    /// Set once the user chose to quit despite unsaved changes.
    allow_quit: bool,
    /// The window's close button started this quit: `quit` then closes only
    /// this window (the process, and its tray, live on). Set by `confirm_close`.
    close_only: bool,
    window_handle: AnyWindowHandle,
    /// An update check or download is running (one at a time).
    update_busy: bool,
    /// After the next real quit, start this (freshly updated) binary.
    relaunch_exe: Option<PathBuf>,
    /// Suppresses session writes while batch-restoring tabs.
    restoring_session: bool,
    /// Debounce token for persisting window bounds while resizing.
    window_geometry_generation: u64,
    /// Debounce token for persisting session (dirty buffers, search, git UI).
    session_persist_generation: u64,
    /// Inline rename / new-file / new-folder field over a tree row (not a modal).
    tree_edit: Option<TreeInlineEdit>,
    /// Path cut / copied in the tree, waiting for Paste (`app/tree.rs`).
    tree_clipboard: Option<tree::TreeClipboard>,
    /// Language servers for the current workspace (rust-analyzer MVP).
    lsp: LspHost,
    /// OS watcher over the workspace roots (`app/watch.rs`).
    fs_watch: Option<crate::watch::FsWatcher>,
    /// Bumps on every restart so a replaced watcher's pump stops applying.
    fs_watch_gen: u64,
    /// Lets a second launch of an already-open folder raise this window.
    instance: Option<crate::instance::Registration>,
    /// Open dirty files whose disk text diverged (warned once each).
    disk_conflicts: std::collections::HashSet<PathBuf>,
    _subscriptions: Vec<Subscription>,
}

impl IsengardApp {
    pub fn new(
        config: AppConfig,
        initial_path: Option<PathBuf>,
        app_menu_bar: Entity<AppMenuBar>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let file_tree = FileTreePanel::new(cx);
        let tree_subscription =
            cx.subscribe(file_tree.state(), |this, _, event: &TreeEvent, cx| {
                this.file_tree.handle_event(event, cx);
                // Expand / collapse bursts: one debounced save, not one per row.
                this.schedule_persist_session(cx);
            });

        let search = cx.new(|cx| SearchPanel::new(window, cx));
        let search_subscription = cx.subscribe_in(
            &search,
            window,
            |this, _, event: &SearchPanelEvent, window, cx| match event {
                SearchPanelEvent::QueryChanged(query) => {
                    this.schedule_search(query.clone(), cx);
                    this.schedule_persist_session(cx);
                }
                SearchPanelEvent::OpenMatch(hit) => {
                    this.open_search_match(hit, window, cx);
                }
                SearchPanelEvent::ReplaceInFile(path) => {
                    this.replace_in_file(path.clone(), window, cx);
                }
                SearchPanelEvent::ReplaceAll => {
                    this.confirm_replace_all(window, cx);
                }
            },
        );

        let git = cx.new(|cx| GitPanel::new(window, cx));
        let git_subscription = cx.subscribe_in(
            &git,
            window,
            |this, _, event: &GitPanelEvent, window, cx| match event {
                GitPanelEvent::OpenDiff {
                    repo,
                    path,
                    rel_path,
                    status,
                    old_rel_path,
                } => {
                    this.open_git_diff(
                        repo.clone(),
                        path.clone(),
                        rel_path.clone(),
                        *status,
                        old_rel_path.clone(),
                        true,
                        window,
                        cx,
                    );
                }
                GitPanelEvent::OpenConflict {
                    repo,
                    path,
                    rel_path,
                } => {
                    this.open_git_conflict(
                        repo.clone(),
                        path.clone(),
                        rel_path.clone(),
                        true,
                        window,
                        cx,
                    );
                }
                GitPanelEvent::OpenFile { path } => {
                    this.open_file(path, true, window, cx);
                }
                GitPanelEvent::ReloadFile { path } => {
                    this.reload_open_file_from_disk(path, window, cx);
                }
                GitPanelEvent::CloseConflictPreview { path } => {
                    this.close_conflict_preview(path, cx);
                }
                GitPanelEvent::ConfirmDiscardFile {
                    repo,
                    rel_path,
                    status,
                    old_rel_path,
                } => {
                    this.confirm_git_discard_file(
                        repo.clone(),
                        rel_path.clone(),
                        *status,
                        old_rel_path.clone(),
                        window,
                        cx,
                    );
                }
                GitPanelEvent::ConfirmDiscardAll { repo, count } => {
                    this.confirm_git_discard_all(repo.clone(), *count, window, cx);
                }
                GitPanelEvent::SuggestCommitAi { root, paths } => {
                    this.suggest_git_commit_ai(root.clone(), paths.clone(), window, cx);
                }
                GitPanelEvent::ToastError(msg) => {
                    notify_error(msg.clone(), window, cx);
                }
                GitPanelEvent::ToastSuccess(msg) => {
                    notify_success(msg.clone(), window, cx);
                }
                GitPanelEvent::DiscardedPaths { paths } => {
                    if let Some(agent) = this.agent.clone() {
                        agent.update(cx, |agent, cx| {
                            agent.note_discarded_paths(paths, cx);
                        });
                    }
                }
                GitPanelEvent::DiscardedRepo { root } => {
                    if let Some(agent) = this.agent.clone() {
                        agent.update(cx, |agent, cx| {
                            agent.note_discarded_repo(root, cx);
                        });
                    }
                }
                GitPanelEvent::StatusUpdated => {
                    let dirty = this.git.read(cx).dirty_paths();
                    this.file_tree.set_git_dirty(dirty, cx);
                    cx.notify();
                }
                GitPanelEvent::UiChanged => {
                    this.schedule_persist_session(cx);
                }
            },
        );

        let weak = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            weak.update(cx, |this, cx| {
                // A plain close is not a pending "restart to update".
                this.relaunch_exe = None;
                this.persist_window_geometry(window);
                this.persist_session(cx);
                let close = this.confirm_quit(window, cx);
                if close {
                    // The window goes away but the process may stay (tray).
                    this.terminal.update(cx, |term, _| term.terminate_all());
                }
                close
            })
            .unwrap_or(true)
        });

        let bounds_sub = cx.observe_window_bounds(window, |this, window, cx| {
            this.schedule_persist_window_geometry(window, cx);
        });
        // Watcher can miss events while the window is inactive / after sleep.
        let activation_sub = cx.observe_window_activation(window, |this, window, cx| {
            this.window_active = window.is_window_active();
            if this.window_active {
                if let Some(instance) = &this.instance {
                    instance.touch();
                }
                this.reconcile_open_tabs_with_disk(window, cx);
            }
        });

        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        cx.set_global(actions::ActiveIsengard(cx.weak_entity()));

        let terminal_shell = config.terminal_shell.clone();
        let terminal_scrollbar = config.terminal_scrollbar;
        let terminal_failure_sound = config.terminal_failure_sound;
        let terminal = cx.new(|_| {
            let mut panel = TerminalPanel::new(&[]);
            panel.set_shell(terminal_shell);
            panel.set_show_scrollbar(terminal_scrollbar);
            panel.set_failure_sound(terminal_failure_sound);
            panel
        });
        let terminal_sub = cx.observe(&terminal, |_, _, cx| cx.notify());
        let task_exit_sub = cx.subscribe_in(
            &terminal,
            window,
            |this, _, exited: &crate::terminal::panel::TaskExited, window, cx| {
                this.on_task_exited(exited, window, cx)
            },
        );

        let mut app = Self {
            config,
            focus_handle,
            workspace: Workspace::default(),
            file_tree,
            search,
            git,
            // ponytail: QA/demo only (`ISENGARD_OPEN_GIT=1 cargo run -- folder`).
            sidebar_view: if std::env::var_os("ISENGARD_OPEN_GIT").is_some() {
                SidebarView::Git
            } else {
                SidebarView::Files
            },
            ssh_hosts: Vec::new(),
            docker: Default::default(),
            container_rows: Vec::new(),
            search_generation: 0,
            search_cancel: Arc::new(AtomicBool::new(false)),
            search_hit_decorations: None,
            selection_match_decorations: HashMap::new(),
            selection_match_gen: 0,
            selection_match_last_range: HashMap::new(),
            status_bar_cursor: None,
            quick_fixes: Default::default(),
            jdks: Vec::new(),
            jdks_scanned: false,
            java_project: false,
            java_lombok: false,
            java_lombok_offered: false,
            java_builds: Vec::new(),
            java_folded: std::collections::HashSet::new(),
            indent_menu_open: false,
            java_services: Vec::new(),
            java_services_gen: 0,
            java_runs: Vec::new(),
            java_multi_services: std::collections::HashSet::new(),
            java_skip_start_all: std::collections::HashSet::new(),
            java_maven: Default::default(),
            java_service_options: Default::default(),
            java_expanded: std::collections::HashSet::new(),
            java_launching: HashMap::new(),
            java_reactors: HashMap::new(),
            java_started_env: HashMap::new(),
            java_home: None,
            jdk_picker_open: false,
            screenshot: Default::default(),
            jdk_missing_shown: false,
            jdtls_old_jdk_warned: false,
            lsp_catalog_open: false,
            usage_open: false,
            window_active: true,
            svg_preview: std::cell::RefCell::new(None),
            lsp_repaint_gen: std::cell::Cell::new(0),
            usage: crate::resources::Usage::default(),
            tabs: TabList::default(),
            app_menu_bar,
            terminal,
            sidebar_width: DEFAULT_SIDEBAR_WIDTH,
            sidebar_visible: true,
            terminal_height: DEFAULT_TERMINAL_HEIGHT,
            agent: None,
            agents: HashMap::new(),
            agent_visible: false,
            agent_width: DEFAULT_AGENT_WIDTH,
            pending_commit_suggest: None,
            allow_quit: false,
            close_only: false,
            window_handle: window.window_handle(),
            update_busy: false,
            relaunch_exe: None,
            restoring_session: false,
            window_geometry_generation: 0,
            session_persist_generation: 0,
            tree_edit: None,
            tree_clipboard: None,
            lsp: LspHost::default(),
            fs_watch: None,
            fs_watch_gen: 0,
            instance: None,
            disk_conflicts: std::collections::HashSet::new(),
            _subscriptions: vec![
                tree_subscription,
                search_subscription,
                git_subscription,
                bounds_sub,
                activation_sub,
                terminal_sub,
                task_exit_sub,
            ],
        };

        app.lsp.set_settings(app.config.lsp.clone());
        let app_weak = cx.weak_entity();
        app.lsp
            .set_workspace_edit_handler(Rc::new(move |edit, window, cx| {
                let _ = app_weak.update(cx, |this, cx| {
                    this.apply_workspace_edit(edit, window, cx);
                });
            }));
        app.start_lsp_event_pump(cx);
        app.start_instance_listener(window, cx);
        // Tests feed samples by hand; a real sampler would race the harness.
        #[cfg(not(test))]
        app.start_usage_sampler(cx);

        // Otherwise start on the welcome screen. Deferred: these can raise a
        // toast ("Folder not found"), which needs the window's Root, and that
        // only exists once `open_window`'s build closure (this fn) returns.
        let this = cx.entity().downgrade();
        window.defer(cx, move |window, cx| {
            let _ = this.update(cx, |app, cx| match initial_path {
                Some(path) if Workspace::is_workspace_file(&path) => {
                    app.open_workspace_file(&path, window, cx)
                }
                Some(path) if path.is_dir() => app.open_folder(&path, window, cx),
                Some(path) if path.is_file() => {
                    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                        app.open_folder(parent, window, cx);
                    }
                    app.open_file(&path, true, window, cx);
                }
                _ => {}
            });
        });

        app.refresh_menus(cx);
        app.check_for_updates_on_start(window, cx);
        // `new` runs inside `open_window`'s build closure, before the window's
        // Root exists: opening a dialog now panics ("component window state is
        // missing"), which is what a PC without Bun hit on every launch.
        let this = cx.entity().downgrade();
        window.defer(cx, move |window, cx| {
            let _ = this.update(cx, |app, cx| app.check_bun_on_start(window, cx));
        });
        app
    }
}
