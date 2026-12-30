//! Bottom terminal panel: multi-tab shells + Kit chrome.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui_kit::assets::IconName as LucideIcon;
use gpui_kit::component::{
    ActiveTheme as _, IconName, Selectable as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonGroup, ButtonVariants as _},
    h_flex, h_resizable,
    resizable::resizable_panel,
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use serde::Deserialize;

use crate::editor::document;
use crate::editor::tabs::reorder_for_drop_before;
use crate::resources::{Bucket, Pid, Root, Sampler, Usage, fmt_bytes, fmt_cpu};
use crate::terminal::colors::ColorPalette;
use crate::terminal::pty::{PtySession, TerminalCommand};
use crate::terminal::view::{TerminalConfig, TerminalView};
use crate::theme;
use crate::ui::tab_drag::{TabDragPreview, TerminalTabDrag};

/// Runs when a one-off command tab's program exits.
type ExitHook = Box<dyn Fn(&mut Window, &mut App)>;

struct TerminalTab {
    id: usize,
    title: String,
    cwd: PathBuf,
    /// One-off program tabs (agent login) are not restored with the session.
    persist: bool,
    /// Build / run task tab (see [`TerminalPanel::running_tasks`]).
    task: Option<TaskState>,
    view: Entity<TerminalView>,
    /// Kept so the PTY stays alive for the life of the tab.
    _session: PtySession,
}

/// How long a service gets to shut down after Ctrl+C before it is killed
/// (a Spring app with graceful shutdown needs a few seconds).
const STOP_GRACE: std::time::Duration = std::time::Duration::from_secs(10);

/// A tab shows its memory only above this size (a bare shell is ~5 MB).
const TAB_LABEL_MIN_BYTES: u64 = 50 * 1024 * 1024;

/// How long a task counts as "starting" when it never announces readiness
/// (a plain `main` prints no "started" line).
const STARTUP_GRACE: std::time::Duration = std::time::Duration::from_secs(45);

/// What a task tab is doing, for the Java view's loading indicators.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskPhase {
    /// Launched, not ready yet (no port / "Started … in N seconds" seen, and
    /// the grace period has not run out).
    Starting,
    Running,
    /// Stop requested (Ctrl+C sent), program still alive.
    Stopping,
}

/// What the panel knows about a Maven / Gradle / service tab.
#[derive(Debug, Clone)]
struct TaskState {
    /// What the tab is an instance of (a service, a Maven task, …): tabs with
    /// the same key are instances of one thing and group together in the menu.
    group: String,
    /// Display name without the instance number.
    name: String,
    /// 1-based, per group; a later instance never reuses a number.
    instance: u32,
    /// Started next to a running instance (took a free port); a restart keeps it.
    extra: bool,
    /// The program has not exited yet.
    running: bool,
    /// Port the program said it listens on (Spring Boot, Quarkus, …).
    port: Option<u16>,
    /// The program said it is up (port announced / "Started … in N seconds").
    ready: bool,
    started: std::time::Instant,
    /// Stop requested: the tab closes by itself once the program exits.
    stopping: bool,
    /// …and the service starts again afterwards.
    restart: bool,
    /// Every process seen under the tab's shell (samples + a snapshot at Stop).
    /// The shell may exit while its children keep the port.
    tree: Vec<Pid>,
}

impl TaskState {
    fn phase(&self) -> TaskPhase {
        if self.stopping {
            TaskPhase::Stopping
        } else if !self.ready && self.started.elapsed() < STARTUP_GRACE {
            TaskPhase::Starting
        } else {
            TaskPhase::Running
        }
    }
}

/// Which list of the panel a tab is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabGroup {
    /// Plain shells and one-off programs (SSH, agent login).
    Terminal,
    /// Tabs started from the Java menus (services, Maven / Gradle tasks).
    Services,
}

/// Narrowest tab list whose Terminal / Services switch has room for text.
const SWITCH_LABELS_MIN_WIDTH: f32 = 280.;

/// Narrowest tab list while the switch is shown (its header must fit).
const SWITCH_MIN_WIDTH: f32 = 150.;

/// What a new task tab is an instance of.
pub struct TaskSpec {
    /// Tab title (a further instance is numbered by the panel).
    pub title: String,
    /// Group key, see [`TaskState::group`].
    pub group: String,
    pub extra: bool,
    /// A restart keeps the instance number of the tab it replaces.
    pub instance: Option<u32>,
}

/// A task program ended (the tab stays until the panel closes it).
pub struct TaskExited {
    pub id: usize,
    pub group: String,
    /// It was stopped by a Restart: start the service again.
    pub restart: bool,
    pub extra: bool,
    pub instance: u32,
    /// Exit status of the program; `None` when it was stopped or unknown.
    pub code: Option<u32>,
    /// The user ended it (Stop, Restart, closing the tab).
    pub stopped: bool,
}

impl EventEmitter<TaskExited> for TerminalPanel {}

/// A task tab whose program is still running (the Java view's running list).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningTask {
    pub id: usize,
    /// Tab title (`Name`, or `Name (2)` for a further instance).
    pub title: String,
    /// Group key shared by every instance of the same service / task.
    pub group: String,
    /// Display name without the instance number.
    pub name: String,
    pub instance: u32,
    pub port: Option<u16>,
    pub phase: TaskPhase,
    /// Being stopped for a Restart.
    pub restarting: bool,
    pub extra: bool,
    /// Resident memory of the tab's whole process tree (`None` before the
    /// first sample).
    pub mem: Option<u64>,
    /// CPU of that tree in whole percent of the machine.
    pub cpu: Option<u32>,
}

/// A server announcing it is up without naming a port (non-web apps).
pub fn detect_ready(text: &str) -> bool {
    use std::sync::LazyLock;
    static READY: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?i)\bstarted\s+(?:\S+\s+)?in\s+[\d.]+\s*(?:seconds?|s)\b").unwrap()
    });
    READY.is_match(text)
}

/// Port a server announced in its output, e.g. `Tomcat started on port 8080 (http)`
/// or `Listening on: http://localhost:8080`.
pub fn detect_port(text: &str) -> Option<u16> {
    use std::sync::LazyLock;
    static ANSI: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]").unwrap());
    static PORT: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)(?:started on ports?(?:\(s\))?:?\s+|listening on:?\s+https?://[^\s:/]+:)(\d{2,5})\b",
        )
        .unwrap()
    });
    let clean = ANSI.replace_all(text, "");
    PORT.captures(&clean)?.get(1)?.as_str().parse().ok()
}

impl TerminalTab {
    fn group(&self) -> TabGroup {
        if self.task.is_some() {
            TabGroup::Services
        } else {
            TabGroup::Terminal
        }
    }

    fn is_busy(&self) -> bool {
        self.task.as_ref().is_some_and(|t| t.running) || self._session.has_foreground_process()
    }

    /// Dropping a tab stops the program it is running (servers must not keep
    /// their port). Off the UI thread: the stop waits up to ~1s for a graceful exit.
    fn stop_in_background(self) {
        // A finished task can still have left children holding its port.
        let tree = self
            .task
            .as_ref()
            .map(|t| t.tree.clone())
            .unwrap_or_default();
        let busy = self.is_busy();
        if !busy && tree.is_empty() {
            return;
        }
        let is_task = self.task.is_some();
        let mut session = self._session;
        std::thread::spawn(move || {
            if busy {
                if is_task {
                    session.terminate_task();
                } else {
                    session.terminate();
                }
            }
            crate::terminal::pty::kill_pids(&tree);
        });
    }
}

/// Ask the app to close terminal tab `id` (it confirms first when the tab is
/// still running something).
#[derive(Action, Clone, PartialEq, Deserialize)]
#[action(namespace = isengard, no_json)]
pub struct CloseTerminalTab {
    pub id: usize,
}

/// Host view for the integrated terminal: tab strip + active [`TerminalView`].
pub struct TerminalPanel {
    visible: bool,
    tabs: Vec<TerminalTab>,
    /// List on screen (see [`Self::group`] for the one in effect).
    group: TabGroup,
    /// Selected tab id of each [`TabGroup`], indexed by it.
    selected: [Option<usize>; 2],
    /// The workspace is a Java project: offer the Terminal / Services switch.
    java: bool,
    /// A closed tab took keyboard focus with it and nothing replaced it.
    orphaned_focus: bool,
    next_id: usize,
    /// Extra env for new plain shells (e.g. `JAVA_HOME` of the project JDK).
    shell_env: Vec<(String, String)>,
    /// Draw a scrollbar in new terminal tabs (`config.json` `terminal_scrollbar`).
    show_scrollbar: bool,
    /// Play a sound when a command fails (`config.json` `terminal_failure_sound`);
    /// shared with every tab so a change applies at once.
    failure_sound: Arc<AtomicBool>,
    /// Program new plain shells run (`None` → system default).
    shell: Option<String>,
    /// Latest RAM / CPU sample (labels on the tabs, Java view).
    usage: Usage,
    /// Process-table reader for the stop checks (kept: creating one is slow).
    sampler: std::sync::Arc<parking_lot::Mutex<Sampler>>,
    /// Window of the last task tab: stopped tabs close themselves through it.
    window: Option<AnyWindowHandle>,
    /// Width of the vertical tab list (resizable; kept while the app runs).
    tabs_width: f32,
}

impl TerminalPanel {
    pub fn new(_workspace_folders: &[PathBuf]) -> Self {
        Self {
            visible: false,
            tabs: Vec::new(),
            group: TabGroup::Terminal,
            selected: [None, None],
            java: false,
            orphaned_focus: false,
            next_id: 1,
            shell_env: Vec::new(),
            show_scrollbar: true,
            failure_sound: Arc::new(AtomicBool::new(true)),
            shell: None,
            usage: Usage::default(),
            sampler: std::sync::Arc::new(parking_lot::Mutex::new(Sampler::new())),
            window: None,
            tabs_width: 168.,
        }
    }

    /// Env applied to shells opened from now on (existing tabs keep theirs).
    pub fn set_shell_env(&mut self, env: Vec<(String, String)>) {
        self.shell_env = env;
    }

    /// Process trees to measure: one per tab (service tabs apart from shells).
    pub fn usage_roots(&self) -> Vec<Root> {
        self.tabs
            .iter()
            .filter_map(|t| {
                let bucket = if t.task.is_some() {
                    Bucket::Task(t.id)
                } else {
                    Bucket::Shell(t.id)
                };
                Some(Root {
                    bucket,
                    pid: t._session.pid()?,
                })
            })
            .collect()
    }

    /// Display name of a tab for the usage list.
    pub fn tab_title(&self, id: usize) -> Option<&str> {
        self.tabs
            .iter()
            .find(|t| t.id == id)
            .map(|t| t.title.as_str())
    }

    #[cfg(test)]
    pub fn active_title_for_test(&self) -> Option<&str> {
        self.active_tab().map(|t| t.title.as_str())
    }

    #[cfg(test)]
    pub fn active_id_for_test(&self) -> Option<usize> {
        self.active_tab().map(|t| t.id)
    }

    /// The switch is offered for Java projects, and whenever a task tab exists
    /// (it must stay reachable).
    pub fn has_switch(&self) -> bool {
        self.java || self.tabs.iter().any(|t| t.task.is_some())
    }

    /// The list on screen: always Terminal without the switch.
    pub fn group(&self) -> TabGroup {
        if self.has_switch() {
            self.group
        } else {
            TabGroup::Terminal
        }
    }

    pub fn set_java(&mut self, java: bool, cx: &mut Context<Self>) {
        if self.java != java {
            self.java = java;
            cx.notify();
        }
    }

    pub fn show_group(&mut self, group: TabGroup, window: &mut Window, cx: &mut Context<Self>) {
        self.group = group;
        self.focus_active(window, cx);
        cx.notify();
    }

    /// True once after a closed tab left keyboard focus with nowhere to go.
    pub fn take_orphaned_focus(&mut self) -> bool {
        std::mem::take(&mut self.orphaned_focus)
    }

    fn active_tab(&self) -> Option<&TerminalTab> {
        let id = self.selected[self.group() as usize]?;
        self.tabs.iter().find(|t| t.id == id)
    }

    /// Store the latest sample (tab labels, Java view).
    pub fn set_usage(&mut self, usage: Usage, cx: &mut Context<Self>) {
        // Only tab rows are shown here; editor / server changes need no repaint.
        let tab_rows = |b: &Bucket| matches!(b, Bucket::Task(_) | Bucket::Shell(_));
        let changed = usage.signature_of(tab_rows) != self.usage.signature_of(tab_rows);
        for tab in &mut self.tabs {
            let Some(task) = tab.task.as_mut() else {
                continue;
            };
            for pid in usage
                .row(&Bucket::Task(tab.id))
                .map_or(&[][..], |row| &row.pids)
            {
                if !task.tree.contains(pid) {
                    task.tree.push(*pid);
                }
            }
        }
        self.usage = usage;
        if changed {
            cx.notify();
        }
    }

    /// Shell for plain tabs opened from now on (existing tabs keep theirs).
    pub fn set_show_scrollbar(&mut self, show: bool) {
        self.show_scrollbar = show;
    }

    pub fn set_failure_sound(&mut self, on: bool) {
        self.failure_sound.store(on, Ordering::Relaxed);
    }

    pub fn failure_sound(&self) -> bool {
        self.failure_sound.load(Ordering::Relaxed)
    }

    pub fn set_shell(&mut self, shell: Option<String>) {
        self.shell = shell;
    }

    #[cfg(test)]
    pub fn shell(&self) -> Option<&str> {
        self.shell.as_deref()
    }

    #[cfg(test)]
    pub fn shell_env(&self) -> &[(String, String)] {
        &self.shell_env
    }

    /// Task tabs whose program is still running, oldest first.
    pub fn running_tasks(&self) -> Vec<RunningTask> {
        self.tabs
            .iter()
            .filter_map(|t| {
                let task = t.task.as_ref().filter(|task| task.running)?;
                Some(RunningTask {
                    id: t.id,
                    title: t.title.clone(),
                    group: task.group.clone(),
                    name: task.name.clone(),
                    instance: task.instance,
                    port: task.port,
                    phase: task.phase(),
                    restarting: task.stopping && task.restart,
                    extra: task.extra,
                    mem: self.usage.row(&Bucket::Task(t.id)).map(|row| row.mem),
                    cpu: self
                        .usage
                        .row(&Bucket::Task(t.id))
                        .map(|row| row.cpu.round() as u32),
                })
            })
            .collect()
    }

    /// Stop one task: Ctrl+C right after the tree is noted, and the tab closes
    /// once the shell **and** everything it started has exited. Whatever is
    /// still alive after [`STOP_GRACE`] is killed. `restart` makes the app start
    /// the service again afterwards. Asking again while it is stopping does not
    /// send a second Ctrl+C.
    pub fn stop_task(&mut self, id: usize, restart: bool, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else {
            return;
        };
        let Some(task) = tab.task.as_mut().filter(|t| t.running) else {
            return;
        };
        task.restart |= restart;
        if !task.stopping {
            task.stopping = true;
            let root = tab._session.pid();
            let sampler = self.sampler.clone();
            cx.spawn(async move |this, cx| {
                // Note what runs under the shell first: once the shell exits
                // its children are orphans and cannot be found by parent.
                let seen = cx
                    .background_executor()
                    .spawn(async move {
                        root.map(|r| sampler.lock().descendants_of(r))
                            .unwrap_or_default()
                    })
                    .await;
                let sent = this.update(cx, |this, cx| {
                    let Some(tab) = this.tabs.iter_mut().find(|t| t.id == id) else {
                        return;
                    };
                    if let Some(task) = tab.task.as_mut() {
                        for pid in seen {
                            if !task.tree.contains(&pid) {
                                task.tree.push(pid);
                            }
                        }
                    }
                    tab.view.update(cx, |view, _| view.interrupt());
                });
                if sent.is_err() {
                    return;
                }
                // A service that ignores Ctrl+C (or a batch prompt nobody
                // answered) would otherwise hang the Stop button for good.
                cx.background_executor().timer(STOP_GRACE).await;
                this.update(cx, |this, cx| this.force_stop_task(id, cx))
                    .ok();
            })
            .detach();
        }
        cx.notify();
    }

    /// Kill what is left of a task that is still "stopping", then close it.
    fn force_stop_task(&mut self, id: usize, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else {
            return;
        };
        let Some(task) = tab.task.as_ref().filter(|t| t.running && t.stopping) else {
            return;
        };
        let mut pids = task.tree.clone();
        pids.extend(tab._session.pid().and_then(|pid| {
            // Start time of the shell, from the sampled tree when known.
            task.tree.iter().find(|(p, _)| *p == pid).copied()
        }));
        tab._session.kill_shell();
        let title = tab.title.clone();
        cx.spawn(async move |this, cx| {
            let left = cx
                .background_executor()
                .spawn(async move { crate::terminal::pty::kill_pids(&pids) })
                .await;
            this.update(cx, |this, cx| {
                if !left.is_empty() {
                    log::warn!("terminal: {title}: still running after kill: {left:?}");
                    if let Some(handle) = this.window {
                        let pids: Vec<String> = left.iter().map(|(p, _)| p.to_string()).collect();
                        let text = format!("{title}: could not end process {}", pids.join(", "));
                        _ = handle.update(cx, move |_, window, cx| {
                            crate::ui::components::notify_warning(text, window, cx)
                        });
                    }
                }
                // Close the tab even then, so Stop never hangs.
                this.set_task_closed(id, None, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Notice that a task has ended. The pty output is no guide: it stays open
    /// on Windows (ConPTY) and while any child holds the terminal on Unix. A
    /// task is over when its shell has exited; after a Stop also when nothing it
    /// started is left, so a restart finds the port free.
    fn watch_task_exit(&self, id: usize, cx: &mut Context<Self>) {
        enum Check {
            Over,
            Waiting,
            ShellGone(Option<u32>, bool),
            ShellGoneStopping(Vec<Pid>),
        }
        let sampler = self.sampler.clone();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(300))
                    .await;
                let Ok(check) = this.update(cx, |this, _| {
                    let sound = this.failure_sound();
                    let Some(tab) = this.tabs.iter_mut().find(|t| t.id == id) else {
                        return Check::Over;
                    };
                    let Some(task) = tab.task.as_ref().filter(|t| t.running) else {
                        return Check::Over;
                    };
                    let stopping = task.stopping;
                    let tree = task.tree.clone();
                    if !tab._session.has_exited() {
                        Check::Waiting
                    } else if stopping {
                        Check::ShellGoneStopping(tree)
                    } else {
                        let code = tab._session.exit_code();
                        Check::ShellGone(code, sound)
                    }
                }) else {
                    break;
                };
                let mut exit_code = None;
                let ended = match check {
                    Check::Over => break,
                    Check::Waiting => false,
                    Check::ShellGone(code, sound) => {
                        exit_code = code;
                        // 130 / 143: Ctrl+C or SIGTERM, not a failure.
                        if sound && code.is_some_and(|c| !matches!(c, 0 | 130 | 143)) {
                            crate::notify::play_failure_sound();
                        }
                        true
                    }
                    Check::ShellGoneStopping(tree) => {
                        let sampler = sampler.clone();
                        let left = cx
                            .background_executor()
                            .spawn(async move { sampler.lock().alive(&tree) })
                            .await;
                        left.is_empty()
                    }
                };
                if ended {
                    this.update(cx, |this, cx| this.set_task_closed(id, exit_code, cx))
                        .ok();
                    break;
                }
            }
        })
        .detach();
    }

    /// [`Self::stop_task`] for every running instance of `group`; returns how many.
    pub fn stop_group(&mut self, group: &str, restart: bool, cx: &mut Context<Self>) -> usize {
        let ids: Vec<usize> = self
            .running_tasks()
            .iter()
            .filter(|t| t.group == group)
            .map(|t| t.id)
            .collect();
        for id in &ids {
            self.stop_task(*id, restart, cx);
        }
        ids.len()
    }

    /// [`Self::stop_task`] for every running task tab; returns how many.
    pub fn stop_tasks(&mut self, cx: &mut Context<Self>) -> usize {
        let ids: Vec<usize> = self.running_tasks().iter().map(|t| t.id).collect();
        for id in &ids {
            self.stop_task(*id, false, cx);
        }
        ids.len()
    }

    fn task_mut(&mut self, id: usize) -> Option<&mut TaskState> {
        self.tabs
            .iter_mut()
            .find(|t| t.id == id)
            .and_then(|t| t.task.as_mut())
    }

    fn set_task_port(&mut self, id: usize, port: u16, cx: &mut Context<Self>) {
        if let Some(task) = self.task_mut(id) {
            task.port = Some(port);
            task.ready = true;
            cx.notify();
        }
    }

    fn set_task_ready(&mut self, id: usize, cx: &mut Context<Self>) {
        if let Some(task) = self.task_mut(id) {
            task.ready = true;
            cx.notify();
        }
    }

    fn set_task_closed(&mut self, id: usize, code: Option<u32>, cx: &mut Context<Self>) {
        let Some(task) = self.task_mut(id) else {
            return;
        };
        // The force kill and the exit watcher can both report one exit.
        if !task.running {
            return;
        }
        task.running = false;
        let exited = TaskExited {
            id,
            group: task.group.clone(),
            restart: task.restart,
            extra: task.extra,
            instance: task.instance,
            code,
            stopped: task.stopping,
        };
        let close = task.stopping;
        cx.emit(exited);
        if close {
            // A stop the user asked for also closes the terminal. Deferred:
            // we are inside a panel update, closing needs the window.
            if let Some(handle) = self.window {
                let panel = cx.entity().downgrade();
                cx.defer(move |cx| {
                    _ = handle.update(cx, move |_, window, cx| {
                        _ = panel.update(cx, |p, cx| p.close_tab_with(id, false, window, cx));
                        window.dispatch_action(Box::new(crate::app::TerminalTabsChanged), cx);
                    });
                });
            }
        }
        cx.notify();
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// True when at least one shell session exists (even if the panel is minimized).
    pub fn has_sessions(&self) -> bool {
        !self.tabs.is_empty()
    }

    /// Tabs whose shell is running a foreground program (build, server, …).
    pub fn busy_tab_count(&self) -> usize {
        self.tabs.iter().filter(|tab| tab.is_busy()).count()
    }

    /// The tab runs a program (task still alive, or a foreground job in a shell).
    pub fn tab_is_busy(&self, id: usize) -> bool {
        self.tabs.iter().any(|t| t.id == id && t.is_busy())
    }

    /// Stop every tab's running program (called on quit).
    pub fn terminate_all(&mut self) {
        let mut left: Vec<Pid> = Vec::new();
        for tab in &mut self.tabs {
            if let Some(task) = &tab.task {
                left.extend(task.tree.iter().copied());
                tab._session.terminate_task();
            } else {
                tab._session.terminate();
            }
        }
        // Children the shells left behind must not keep their ports either.
        crate::terminal::pty::kill_pids(&left);
    }

    pub fn focus_handle(&self, cx: &App) -> Option<FocusHandle> {
        self.active_tab()
            .map(|tab| tab.view.read(cx).focus_handle().clone())
    }

    /// Types `text` into the active tab's prompt without pressing Enter.
    pub fn type_in_active(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab() {
            tab.view.update(cx, |view, cx| view.type_text(text, cx));
        }
    }

    /// Test: type `line` into the active tab and press Enter.
    #[cfg(test)]
    pub fn run_line_for_test(&mut self, line: &str, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab() {
            tab.view.update(cx, |view, cx| {
                view.type_text(line, cx);
                view.press_enter_for_test();
            });
        }
    }

    /// Selected text in the active terminal tab, if any.
    pub fn active_selection_text(&self, cx: &App) -> Option<String> {
        self.active_tab()
            .and_then(|tab| tab.view.read(cx).selection_text())
    }

    pub fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.visible = true;
        self.focus_active(window, cx);
        cx.notify();
    }

    pub fn hide(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        cx.notify();
    }

    /// Drop every session (e.g. workspace switch / welcome).
    pub fn clear_sessions(&mut self, cx: &mut Context<Self>) {
        for tab in self.tabs.drain(..) {
            Self::abandon(&tab, cx);
            tab.stop_in_background();
        }
        self.group = TabGroup::Terminal;
        self.selected = [None, None];
        cx.notify();
    }

    /// Cwds of the shell tabs to restore (one-off program tabs are skipped).
    pub fn session_cwds(&self) -> Vec<PathBuf> {
        self.tabs
            .iter()
            .filter(|t| t.persist)
            .map(|t| t.cwd.clone())
            .collect()
    }

    /// Index of the selected shell within [`Self::session_cwds`].
    pub fn active_index(&self) -> usize {
        let selected = self.selected[TabGroup::Terminal as usize];
        let ix = self
            .tabs
            .iter()
            .position(|t| Some(t.id) == selected)
            .unwrap_or(0);
        self.tabs.iter().take(ix).filter(|t| t.persist).count()
    }

    /// Respawn tabs from saved cwds (skips missing directories). Fresh shells —
    /// no scrollback replay.
    pub fn restore_sessions(
        &mut self,
        cwds: &[PathBuf],
        active: usize,
        visible: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for tab in &self.tabs {
            Self::abandon(tab, cx);
        }
        self.tabs.clear();
        self.group = TabGroup::Terminal;
        self.selected = [None, None];
        for cwd in cwds.iter().filter(|p| p.is_dir()) {
            if let Ok(tab) = self.spawn_tab(cwd.clone(), None, false, cx) {
                self.tabs.push(tab);
            }
        }
        if self.tabs.is_empty() {
            self.visible = false;
            cx.notify();
            return;
        }
        let active = active.min(self.tabs.len() - 1);
        self.selected[TabGroup::Terminal as usize] = Some(self.tabs[active].id);
        self.visible = visible;
        if visible {
            self.focus_active(window, cx);
        }
        cx.notify();
    }

    /// Spawn a new tab in `cwd`, select it, and show the panel.
    pub fn add_session(
        &mut self,
        cwd: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let tab = self.spawn_tab(cwd, None, false, cx)?;
        self.push_active(tab, window, cx);
        Ok(())
    }

    /// Run `command` in a new tab titled `title` (not restored with the session).
    /// `on_exit` runs when the program exits (the tab stays open).
    pub fn add_command_session(
        &mut self,
        cwd: PathBuf,
        title: String,
        command: &TerminalCommand,
        on_exit: impl Fn(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let mut tab = self.spawn_tab(cwd, Some((command, Box::new(on_exit))), false, cx)?;
        tab.title = title;
        self.push_active(tab, window, cx);
        Ok(())
    }

    /// Like [`Self::add_command_session`], but the tab counts as a build / run
    /// task: it shows in [`Self::running_tasks`] (with the port it announces)
    /// until its program exits.
    ///
    /// `group` says what the tab is an instance of; a second tab of the same
    /// group is titled `Name (2)` and so on.
    pub fn add_task_session(
        &mut self,
        cwd: PathBuf,
        spec: TaskSpec,
        command: &TerminalCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let mut tab = self.spawn_tab(cwd, Some((command, Box::new(|_, _| {}))), true, cx)?;
        // A restart must not pull the user out of the shell they are in.
        let keep_shell = spec.instance.is_some()
            && self.visible
            && self.group() == TabGroup::Terminal
            && self.active_tab().is_some();
        let instance = spec.instance.unwrap_or_else(|| {
            self.tabs
                .iter()
                .filter_map(|t| t.task.as_ref())
                .filter(|t| t.group == spec.group)
                .map(|t| t.instance)
                .max()
                .unwrap_or(0)
                + 1
        });
        tab.title = if instance > 1 {
            format!("{} ({instance})", spec.title)
        } else {
            spec.title.clone()
        };
        tab.task = Some(TaskState {
            group: spec.group,
            name: spec.title,
            instance,
            extra: spec.extra,
            running: true,
            port: None,
            ready: false,
            started: std::time::Instant::now(),
            stopping: false,
            restart: false,
            tree: Vec::new(),
        });
        self.window = Some(window.window_handle());
        let id = tab.id;
        if keep_shell {
            self.tabs.push(tab);
            self.selected[TabGroup::Services as usize] = Some(id);
            cx.notify();
        } else {
            self.push_active(tab, window, cx);
        }
        self.watch_task_exit(id, cx);
        // The "starting" indicator ends by itself when no readiness shows up.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(STARTUP_GRACE).await;
            _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
        Ok(())
    }

    fn push_active(&mut self, tab: TerminalTab, window: &mut Window, cx: &mut Context<Self>) {
        self.group = tab.group();
        self.selected[self.group as usize] = Some(tab.id);
        self.tabs.push(tab);
        self.visible = true;
        self.focus_active(window, cx);
        cx.notify();
    }

    pub fn select_tab(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(group) = self
            .tabs
            .iter()
            .find(|t| t.id == id)
            .map(TerminalTab::group)
        {
            self.group = group;
            self.selected[group as usize] = Some(id);
            self.focus_active(window, cx);
            cx.notify();
        }
    }

    /// Move tab `dragged_id` before the tab `before_id` (left-border drop).
    pub fn drop_tab_before(
        &mut self,
        dragged_id: usize,
        before_id: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(from) = self.tabs.iter().position(|t| t.id == dragged_id) else {
            return;
        };
        let Some(before_ix) = self.tabs.iter().position(|t| t.id == before_id) else {
            return;
        };
        let Some((from, to)) = reorder_for_drop_before(from, before_ix) else {
            return;
        };
        self.reorder_tab(from, to, window, cx);
    }

    /// Move tab `dragged_id` to the end of the strip.
    pub fn drop_tab_at_end(
        &mut self,
        dragged_id: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(from) = self.tabs.iter().position(|t| t.id == dragged_id) else {
            return;
        };
        let to = self.tabs.len().saturating_sub(1);
        if from == to {
            return;
        }
        self.reorder_tab(from, to, window, cx);
    }

    fn reorder_tab(&mut self, from: usize, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.tabs.remove(from);
        // Activate the dragged tab.
        self.selected[tab.group() as usize] = Some(tab.id);
        self.tabs.insert(to, tab);
        self.focus_active(window, cx);
        cx.notify();
    }

    /// A task tab is removed while its program still runs: report the end
    /// here, the exit watcher will not find the tab any more.
    fn abandon(tab: &TerminalTab, cx: &mut Context<Self>) {
        let Some(task) = tab.task.as_ref().filter(|t| t.running) else {
            return;
        };
        cx.emit(TaskExited {
            id: tab.id,
            group: task.group.clone(),
            restart: false,
            extra: task.extra,
            instance: task.instance,
            code: None,
            stopped: true,
        });
    }

    /// Close the tabs of `group` whose program has exited.
    pub fn close_finished(&mut self, group: &str, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<usize> = self
            .tabs
            .iter()
            .filter(|t| {
                t.task
                    .as_ref()
                    .is_some_and(|task| !task.running && task.group == group)
            })
            .map(|t| t.id)
            .collect();
        for id in ids {
            self.close_tab_with(id, false, window, cx);
        }
    }

    pub fn close_tab(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.close_tab_with(id, true, window, cx);
    }

    /// `focus` false: do not move keyboard focus to the neighbouring tab (a
    /// stopped service closing itself must not steal focus from the editor).
    fn close_tab_with(
        &mut self,
        id: usize,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        // Close × tooltip can stick if the tab unmounts before Kit's hide settles.
        window.dismiss_tooltip(cx);
        let had_focus = self.tabs[ix]
            .view
            .read(cx)
            .focus_handle()
            .is_focused(window);
        let group = self.tabs[ix].group();
        // Its place among the tabs of the same list.
        let place = self.tabs[..ix]
            .iter()
            .filter(|t| t.group() == group)
            .count();
        let tab = self.tabs.remove(ix);
        Self::abandon(&tab, cx);
        tab.stop_in_background();
        if self.selected[group as usize] == Some(id) {
            let same: Vec<usize> = self
                .tabs
                .iter()
                .filter(|t| t.group() == group)
                .map(|t| t.id)
                .collect();
            self.selected[group as usize] = same.get(place).or(same.last()).copied();
        }
        if self.tabs.is_empty() {
            self.group = TabGroup::Terminal;
            self.visible = false;
        } else if focus || had_focus {
            self.focus_active(window, cx);
            self.orphaned_focus = had_focus && self.active_tab().is_none();
        }
        cx.notify();
    }

    fn focus_active(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.active_tab() {
            let handle = tab.view.read(cx).focus_handle().clone();
            handle.focus(window, cx);
        }
    }

    fn spawn_tab(
        &mut self,
        cwd: PathBuf,
        command: Option<(&TerminalCommand, ExitHook)>,
        task: bool,
        cx: &mut Context<Self>,
    ) -> Result<TerminalTab, String> {
        let cols = 80u16;
        let rows = 24u16;
        let persist = command.is_none();
        let (command, on_exit) = match command {
            Some((command, hook)) => (Some(command), Some(hook)),
            None => (None, None),
        };
        let (session, writer, reader) = match PtySession::spawn(
            &cwd,
            command,
            &self.shell_env,
            self.shell.as_deref(),
            cols,
            rows,
        ) {
            Ok(parts) => parts,
            Err(err) => {
                log::error!("terminal: failed to spawn PTY: {err:#}");
                return Err(format!("Failed to start terminal: {err:#}"));
            }
        };

        let master = session.master_handle();
        let config = TerminalConfig {
            font_family: theme::FONT_FAMILY.into(),
            font_size: cx.theme().mono_font_size,
            cols: cols as usize,
            rows: rows as usize,
            scrollback: 10_000,
            line_height_multiplier: 1.0,
            padding: Edges::all(px(8.)),
            show_scrollbar: self.show_scrollbar,
            colors: palette_from_theme(cx),
        };

        let id = self.next_id;
        let panel = cx.entity().downgrade();
        let failure_sound = self.failure_sound.clone();
        let view = cx.new(|cx| {
            let view =
                TerminalView::new(writer, reader, config, cx).with_resize_callback(move |c, r| {
                    let _ = master.lock().resize(portable_pty::PtySize {
                        cols: c as u16,
                        rows: r as u16,
                        pixel_width: 0,
                        pixel_height: 0,
                    });
                });
            let view = view.with_failure_sound(failure_sound);
            let view = if task {
                // Task tabs report the port the program announces and when it ends.
                let out_panel = panel;
                let mut tail = String::new();
                let (mut ready_sent, mut port_found) = (false, false);
                // After "ready" keep looking for a port for a while only.
                let mut chunks_after_ready = 0u32;
                view.with_taps(
                    move |bytes, cx| {
                        if port_found || chunks_after_ready > 50 {
                            return;
                        }
                        if ready_sent {
                            chunks_after_ready += 1;
                        }
                        tail.push_str(&String::from_utf8_lossy(bytes));
                        if let Some(port) = detect_port(&tail) {
                            port_found = true;
                            _ = out_panel.update(cx, |p, cx| p.set_task_port(id, port, cx));
                        } else if !ready_sent && detect_ready(&tail) {
                            ready_sent = true;
                            _ = out_panel.update(cx, |p, cx| p.set_task_ready(id, cx));
                        } else if tail.len() > 4096 {
                            // Keep a tail: a line may be split across chunks.
                            let mut cut = tail.len() - 1024;
                            while !tail.is_char_boundary(cut) {
                                cut += 1;
                            }
                            tail.drain(..cut);
                        }
                    },
                    // The end of the output is no signal (see `watch_task_exit`).
                    |_| {},
                )
            } else {
                view
            };
            match on_exit {
                Some(hook) => view.with_exit_callback(move |window, cx| hook(window, cx)),
                None => view,
            }
        });

        self.next_id += 1;
        let title = self.title_for(&cwd);
        Ok(TerminalTab {
            id,
            title,
            cwd,
            persist,
            task: None,
            view,
            _session: session,
        })
    }

    fn title_for(&self, cwd: &PathBuf) -> String {
        let base = document::file_name(cwd);
        // Services running in the folder do not number its shells.
        let same = self
            .tabs
            .iter()
            .filter(|t| t.task.is_none() && t.cwd == *cwd)
            .count();
        if same == 0 {
            base
        } else {
            format!("{base} ({})", same + 1)
        }
    }
}

fn palette_from_theme(cx: &App) -> ColorPalette {
    let bg = cx.theme().sidebar;
    let fg = cx.theme().foreground;
    let to_rgb = |c: Hsla| {
        let rgba = c.to_rgb();
        (
            (rgba.r * 255.) as u8,
            (rgba.g * 255.) as u8,
            (rgba.b * 255.) as u8,
        )
    };
    let (br, bg_g, bb) = to_rgb(bg);
    let (fr, fg_g, fb) = to_rgb(fg);
    ColorPalette::builder()
        .background(br, bg_g, bb)
        .foreground(fr, fg_g, fb)
        .cursor(fr, fg_g, fb)
        .build()
}

impl TerminalPanel {
    /// Terminal / Services switch in the tab list header.
    fn render_switch(&self, cx: &mut Context<Self>) -> ButtonGroup {
        let group = self.group();
        let labelled = self.tabs_width >= SWITCH_LABELS_MIN_WIDTH;
        let button = |id: &'static str, of: TabGroup, name: &str| {
            let count = self.tabs.iter().filter(|t| t.group() == of).count();
            let text = format!("{name} {count}");
            let button = Button::new(id).cursor_pointer().selected(group == of);
            if labelled {
                button.label(text)
            } else {
                match of {
                    TabGroup::Terminal => button.icon(IconName::SquareTerminal),
                    TabGroup::Services => button.icon(LucideIcon::Layers),
                }
                .tooltip(text)
            }
        };
        ButtonGroup::new("terminal-group")
            .outline()
            .xsmall()
            .child(button(
                "terminal-group-shells",
                TabGroup::Terminal,
                "Terminal",
            ))
            .child(button(
                "terminal-group-services",
                TabGroup::Services,
                "Services",
            ))
            .on_click(cx.listener(|this, selected: &Vec<usize>, window, cx| {
                let group = if selected.contains(&1) {
                    TabGroup::Services
                } else {
                    TabGroup::Terminal
                };
                this.show_group(group, window, cx);
                window.dispatch_action(Box::new(crate::app::TerminalTabsChanged), cx);
            }))
    }
}

impl Render for TerminalPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.visible {
            return div().into_any_element();
        }

        let active_id = self.active_tab().map(|t| t.id);
        let active_view = self.active_tab().map(|t| t.view.clone());
        let group = self.group();
        let switch = self.has_switch().then(|| self.render_switch(cx));
        let min_width = if switch.is_some() {
            SWITCH_MIN_WIDTH
        } else {
            100.
        };

        let panel = cx.entity().downgrade();
        let tabs_width = px(self.tabs_width.max(min_width));
        let empty = active_view.is_none();
        let terminal_pane = div()
            .size_full()
            .min_w_0()
            .when_some(active_view, |this, view| this.child(view))
            .when(empty, |this| {
                this.child(
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(match group {
                            TabGroup::Terminal => "No terminals open",
                            TabGroup::Services => "No services running",
                        }),
                )
            });
        let tab_list = v_flex()
            .size_full()
            .border_l_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("terminal-shell")
                            .ghost()
                            .cursor_pointer()
                            .xsmall()
                            .icon(IconName::Settings)
                            .tooltip("Terminal settings…")
                            .on_click(|_, window, cx| {
                                window
                                    .dispatch_action(Box::new(crate::app::ChooseTerminalShell), cx);
                            }),
                    )
                    .children(switch)
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new("terminal-new")
                                    .ghost()
                                    .cursor_pointer()
                                    .xsmall()
                                    .icon(IconName::Plus)
                                    .tooltip("New Terminal")
                                    .on_click(|_, window, cx| {
                                        window
                                            .dispatch_action(Box::new(crate::app::NewTerminal), cx);
                                    }),
                            )
                            .child(
                                Button::new("terminal-minimize")
                                    .ghost()
                                    .cursor_pointer()
                                    .xsmall()
                                    .icon(IconName::Minus)
                                    .tooltip("Minimize Terminal")
                                    .on_click(|_, window, cx| {
                                        window.dispatch_action(
                                            Box::new(crate::app::ToggleTerminal),
                                            cx,
                                        );
                                    }),
                            ),
                    ),
            )
            .child({
                let mut tab_els: Vec<AnyElement> = self
                    .tabs
                    .iter()
                    .filter(|tab| tab.group() == group)
                    .map(|tab| {
                        let id = tab.id;
                        let before_id = id;
                        let selected = Some(id) == active_id;
                        let title = tab.title.clone();
                        // Idle shells stay unlabelled; a dev server shows its size.
                        let bucket = if tab.task.is_some() {
                            Bucket::Task(id)
                        } else {
                            Bucket::Shell(id)
                        };
                        let usage_label = self
                            .usage
                            .row(&bucket)
                            .filter(|row| row.mem >= TAB_LABEL_MIN_BYTES)
                            .map(|row| format!("{} · {}", fmt_bytes(row.mem), fmt_cpu(row.cpu)));
                        let drag = TerminalTabDrag {
                            id,
                            title: SharedString::from(title.clone()),
                        };
                        h_flex()
                            .w_full()
                            .py_0p5()
                            .id(ElementId::Name(SharedString::from(format!(
                                "term-tab-{id}"
                            ))))
                            .items_center()
                            .gap_1()
                            .px_2()
                            .cursor_pointer()
                            .rounded(cx.theme().radius)
                            .when(selected, |this| this.bg(cx.theme().muted))
                            .on_drag(drag, |drag, _, _, cx| {
                                cx.new(|_| TabDragPreview::new(drag.title.clone()))
                            })
                            .drag_over::<TerminalTabDrag>(|this, _, _, cx| {
                                this.border_t_2().border_color(cx.theme().drag_border)
                            })
                            .on_drop(cx.listener(
                                move |this, drag: &TerminalTabDrag, window, cx| {
                                    this.drop_tab_before(drag.id, before_id, window, cx);
                                    window.dispatch_action(
                                        Box::new(crate::app::TerminalTabsChanged),
                                        cx,
                                    );
                                },
                            ))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.select_tab(id, window, cx);
                                window
                                    .dispatch_action(Box::new(crate::app::TerminalTabsChanged), cx);
                            }))
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .items_center()
                                    .gap_1()
                                    .text_sm()
                                    .text_color(if selected {
                                        cx.theme().foreground
                                    } else {
                                        cx.theme().muted_foreground
                                    })
                                    .child(IconName::SquareTerminal)
                                    .child(title),
                            )
                            .when_some(usage_label, |this, label| {
                                this.child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(label),
                                )
                            })
                            .child(
                                Button::new(SharedString::from(format!("term-tab-close-{id}")))
                                    .ghost()
                                    .cursor_pointer()
                                    .xsmall()
                                    .icon(IconName::Close)
                                    .tooltip("Close Terminal")
                                    .on_click(cx.listener(move |_, _, window, cx| {
                                        window
                                            .dispatch_action(Box::new(CloseTerminalTab { id }), cx);
                                    })),
                            )
                            .into_any_element()
                    })
                    .collect();
                tab_els.push(
                    div()
                        .id("terminal-tabs-end")
                        .w_full()
                        .flex_1()
                        .min_h_8()
                        .drag_over::<TerminalTabDrag>(|this, _, _, cx| {
                            this.bg(cx.theme().drop_target)
                        })
                        .on_drop(
                            cx.listener(move |this, drag: &TerminalTabDrag, window, cx| {
                                this.drop_tab_at_end(drag.id, window, cx);
                                window
                                    .dispatch_action(Box::new(crate::app::TerminalTabsChanged), cx);
                            }),
                        )
                        .into_any_element(),
                );
                v_flex()
                    .id("terminal-tabs")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .p_1()
                    .overflow_y_scroll()
                    .children(tab_els)
            });
        h_resizable("terminal-tabs-split")
            .on_resize(move |state, _, cx| {
                let width = state.read(cx).sizes().get(1).map(|w| f32::from(*w));
                if let Some(w) = width {
                    let _ = panel.update(cx, |this, cx| {
                        let labelled = this.tabs_width >= SWITCH_LABELS_MIN_WIDTH;
                        this.tabs_width = w.clamp(100., 600.);
                        // The switch changes between text and icons.
                        if labelled != (this.tabs_width >= SWITCH_LABELS_MIN_WIDTH) {
                            cx.notify();
                        }
                    });
                }
            })
            .child(resizable_panel().child(terminal_pane))
            .child(
                resizable_panel()
                    .size(tabs_width)
                    .size_range(px(min_width)..px(600.))
                    .child(tab_list),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::detect_port;

    #[test]
    fn detects_the_port_servers_announce() {
        assert_eq!(
            detect_port("Tomcat started on port 8080 (http) with context path ''"),
            Some(8080)
        );
        assert_eq!(detect_port("Netty started on port 8081"), Some(8081));
        assert_eq!(
            detect_port("Tomcat started on port(s): 9000 (http)"),
            Some(9000)
        );
        assert_eq!(
            detect_port("Jetty started on port(s) 8090 (http/1.1)"),
            Some(8090)
        );
        assert_eq!(
            detect_port("Listening on: http://localhost:8082"),
            Some(8082)
        );
        assert_eq!(
            detect_port("\x1b[32mTomcat started on port 8083\x1b[0m (http)"),
            Some(8083)
        );
        assert_eq!(detect_port("Started App in 3.2 seconds"), None);
        assert!(super::detect_ready(
            "INFO Started ShopApplication in 3.2 seconds (process running for 3.9)"
        ));
        assert!(super::detect_ready("started in 0.9s"));
        assert!(!super::detect_ready("Starting ShopApplication"));
    }
}
