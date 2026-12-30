//! The sidebar's Java view: Services (running + runnable classes) above one
//! section per build tool (Maven, Gradle — tasks and saved run
//! configurations). Also the Java / language-server status-bar items.
use super::*;
use crate::java_tasks::{Build, Service, Tool};
use crate::lsp::ProgressPhase;
use crate::terminal::panel::{RunningTask, TaskPhase};
use gpui_kit::component::Icon;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::spinner::Spinner;
use std::collections::HashSet;

type AppAction = Box<dyn Fn(&mut IsengardApp, &mut Window, &mut Context<IsengardApp>)>;
type ClickAction = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Click handlers that reach the app from the panel's rows.
struct PanelActions {
    app: WeakEntity<IsengardApp>,
}

impl PanelActions {
    fn act(&self, f: AppAction) -> ClickAction {
        let app = self.app.clone();
        Box::new(move |_, window, cx| {
            _ = app.update(cx, |this, cx| f(this, window, cx));
        })
    }
}

/// Left-aligned, full-width menu row. Kit's label-only `Button` centres its
/// text, so menus built from it would not line up with icon rows.
pub(super) fn menu_row(id: impl Into<ElementId>, cx: &App) -> Stateful<Div> {
    let hover = cx.theme().accent.opacity(0.15);
    h_flex()
        .id(id)
        .w_full()
        .items_center()
        .gap_2()
        .px_2()
        .py_1()
        .text_sm()
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
}

/// Like [`menu_row`] but not a click target (no hover fill, no pointer).
pub(super) fn plain_row(id: impl Into<ElementId>) -> Stateful<Div> {
    h_flex()
        .id(id)
        .w_full()
        .items_center()
        .gap_2()
        .px_2()
        .py_1()
        .text_sm()
}

pub(super) fn menu_heading(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .px_2()
        .py_1()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

impl IsengardApp {
    /// jdtls start-up progress while a Java project is open: a spinner with the
    /// import step (`24% Importing project common`), or the error. Nothing
    /// once the server is ready.
    pub(super) fn java_server_status(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.file_tree.is_open() || !self.java_context() {
            return None;
        }
        let progress = self.lsp.progress("jdtls")?;
        let row = h_flex()
            .id("status-java-server")
            .gap_1p5()
            .items_center()
            .flex_shrink_0();
        match progress.phase {
            ProgressPhase::Starting if progress.is_busy(std::time::Instant::now()) => Some(
                row.child(Spinner::new().small())
                    .child(format!("Java · {}", progress.short()))
                    .test_support()
                    .into_any_element(),
            ),
            // A stopped / failed server: the item is the way back.
            ProgressPhase::Error => Some(
                Button::new("status-java-server")
                    .ghost()
                    .cursor_pointer()
                    .xsmall()
                    .icon(Icon::new(LucideIcon::CircleAlert).text_color(cx.theme().danger))
                    .label(format!("Java · {} — Restart", progress.message))
                    .text_color(cx.theme().danger)
                    .tooltip("Restart the Java language server")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.restart_lsp_servers(window, cx);
                    }))
                    .into_any_element(),
            ),
            _ => None,
        }
    }

    /// Background work any language server reports through `$/progress`
    /// (indexing, type-checking, …): a spinner with the newest task, `+N` when
    /// more run. jdtls' import is left to [`Self::java_server_status`] while that spins.
    pub(super) fn lsp_work_status(&self) -> Option<AnyElement> {
        if !self.file_tree.is_open() {
            return None;
        }
        let busy = self.lsp.busy_work(std::time::Instant::now());
        // While jdtls' own start-up item spins it already says the same.
        let java_spins = self
            .lsp
            .progress("jdtls")
            .is_some_and(|p| p.is_busy(std::time::Instant::now()));
        let busy: Vec<_> = busy
            .into_iter()
            .filter(|(s, _)| !(java_spins && *s == "jdtls"))
            .collect();
        let (server, item) = busy.first()?;
        let mut text = format!("{} · {}", crate::lsp::server_label(server), item.short());
        if busy.len() > 1 {
            text.push_str(&format!(" +{}", busy.len() - 1));
        }
        Some(
            h_flex()
                .id("status-lsp-work")
                .gap_1p5()
                .items_center()
                .flex_shrink_0()
                .child(Spinner::new().small())
                .child(text)
                .test_support()
                .into_any_element(),
        )
    }

    /// Whether the Java view has anything to show (else its button is hidden).
    pub(super) fn java_view_available(&self, cx: &App) -> bool {
        !self.java_builds.is_empty()
            || !self.java_services.is_empty()
            || !self.terminal.read(cx).running_tasks().is_empty()
    }

    /// The sidebar strip's Java button. Its marks say how the last import ended
    /// (bottom right) and that something is running (top right).
    pub(super) fn java_view_button(&self, selected: bool, cx: &mut Context<Self>) -> AnyElement {
        let running = self.terminal.read(cx).running_tasks().len();
        let outcome = self.lsp.sync_outcome("jdtls", std::time::Instant::now());
        let (mark, mut tip) = match outcome.map(|o| o.problem.is_some()) {
            Some(false) => (
                Some(
                    Icon::new(LucideIcon::Check)
                        .xsmall()
                        .text_color(cx.theme().success),
                ),
                "Java — synced".to_string(),
            ),
            Some(true) => (
                Some(
                    Icon::new(LucideIcon::CircleX)
                        .xsmall()
                        .text_color(cx.theme().danger),
                ),
                "Java — sync failed, check the build file".to_string(),
            ),
            None => (None, "Java".to_string()),
        };
        if running > 0 {
            tip.push_str(&format!(" · {running} running"));
        }
        let success = cx.theme().success;
        Button::new("sidebar-java")
            .ghost()
            .cursor_pointer()
            .small()
            // Square like its icon-only neighbours (a child gets text padding).
            .w_6()
            .px_0()
            .tooltip(tip)
            .selected(selected)
            .child(
                // Fixed box so the marks sit inside the button's clip.
                div()
                    .relative()
                    .w(px(20.))
                    .h(px(18.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(Icon::new(LucideIcon::Coffee).small())
                    .when(running > 0, |this| {
                        this.child(
                            div()
                                .absolute()
                                .top_0()
                                .right_0()
                                .size(px(6.))
                                .rounded_full()
                                .bg(success),
                        )
                    })
                    .when_some(mark, |this, mark| {
                        this.child(div().absolute().right_0().bottom_0().child(mark))
                    }),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.on_show_java(&ShowJava, window, cx);
            }))
            .into_any_element()
    }

    pub(super) fn on_show_java(
        &mut self,
        _: &ShowJava,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workspace.is_empty() {
            return;
        }
        self.sidebar_view = SidebarView::Java;
        self.sidebar_visible = true;
        self.persist_session(cx);
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn toggle_java_section(&mut self, section: &'static str, cx: &mut Context<Self>) {
        if !self.java_folded.remove(section) {
            self.java_folded.insert(section);
        }
        cx.notify();
    }

    /// The docked view: everything scrolls as one.
    pub(super) fn render_java_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let actions = PanelActions {
            app: cx.entity().downgrade(),
        };
        let running = self.terminal.read(cx).running_tasks();
        let stale: HashSet<String> = running
            .iter()
            .map(|t| t.group.clone())
            .filter(|g| self.env_restart_required(g))
            .collect();
        let launching: HashSet<String> = self.java_launching.keys().cloned().collect();
        let mut sections: Vec<AnyElement> = Vec::new();
        if !self.java_services.is_empty() || !running.is_empty() {
            sections.push(services_section(
                &actions,
                &running,
                &self.java_services,
                &self.java_skip_start_all,
                &self.java_expanded,
                &launching,
                &stale,
                !self.java_folded.contains("java-section-services"),
                cx,
            ));
        }
        for tool in [Tool::Maven, Tool::Gradle] {
            let builds: Vec<(usize, &Build)> = self
                .java_builds
                .iter()
                .enumerate()
                .filter(|(_, b)| b.tool == tool)
                .collect();
            if builds.is_empty() {
                continue;
            }
            let open = !self.java_folded.contains(build_section_id(tool));
            sections.push(build_section(
                &actions,
                tool,
                &builds,
                &self.java_runs,
                open,
                cx,
            ));
        }
        div()
            .size_full()
            .child(
                v_flex()
                    .size_full()
                    .children(sections)
                    .overflow_y_scrollbar(),
            )
            .into_any_element()
    }
}

/// Title row of a section: a fold button, then its toolbar.
fn section_header(
    actions: &PanelActions,
    id: &'static str,
    title: &'static str,
    open: bool,
    tools: Vec<Button>,
    cx: &App,
) -> impl IntoElement + use<> {
    let on_toggle = actions.act(Box::new(move |this, _, cx| {
        this.toggle_java_section(id, cx)
    }));
    h_flex()
        .w_full()
        .h(px(theme::PANEL_HEADER_ROW_H))
        .flex_none()
        .items_center()
        .justify_between()
        .px_1()
        .border_b_1()
        .border_color(cx.theme().border)
        .child(
            Button::new(id)
                .ghost()
                .cursor_pointer()
                .small()
                .icon(if open {
                    LucideIcon::ChevronDown
                } else {
                    LucideIcon::ChevronRight
                })
                .label(title)
                .on_click(move |e, window, cx| on_toggle(e, window, cx)),
        )
        .child(h_flex().flex_none().children(tools))
}

/// Icon-only toolbar button of a section header.
fn tool_button(id: &'static str, icon: LucideIcon, tip: &'static str, on: ClickAction) -> Button {
    Button::new(id)
        .ghost()
        .cursor_pointer()
        .small()
        .icon(icon)
        .tooltip(tip)
        .on_click(move |e, window, cx| on(e, window, cx))
}

/// Running instances grouped by what started them: one entry per service /
/// task, in start order.
fn group_running(running: &[RunningTask]) -> Vec<(String, Vec<&RunningTask>)> {
    let mut groups: Vec<(String, Vec<&RunningTask>)> = Vec::new();
    for task in running {
        match groups.iter_mut().find(|(key, _)| *key == task.group) {
            Some((_, list)) => list.push(task),
            None => groups.push((task.group.clone(), vec![task])),
        }
    }
    groups
}

/// Muted summary on a group header: the port of a lone instance, else a count.
fn group_summary(instances: &[&RunningTask]) -> String {
    match instances {
        [only] => only
            .port
            .map_or_else(|| "1 running".to_string(), |p| format!(":{p}")),
        many => format!("{} running", many.len()),
    }
}

/// Loading state of a group, from its instances (and launches still waiting
/// for their tab): the control that started the work shows the spinner.
struct GroupBusy {
    /// Play: a launch is pending or an instance is still starting.
    starting: bool,
    /// Stop: an instance is stopping (and is not being restarted).
    stopping: bool,
    /// Restart: an instance is stopping to be started again.
    restarting: bool,
}

impl GroupBusy {
    fn of(instances: &[&RunningTask], launching: bool) -> Self {
        let any = |f: &dyn Fn(&RunningTask) -> bool| instances.iter().any(|t| f(t));
        Self {
            starting: launching || any(&|t| t.phase == TaskPhase::Starting),
            stopping: any(&|t| t.phase == TaskPhase::Stopping && !t.restarting),
            restarting: any(&|t| t.restarting),
        }
    }
}

/// Status mark of an instance: spinner while starting / stopping, else a green square.
fn phase_mark(phase: TaskPhase, cx: &App) -> AnyElement {
    match phase {
        TaskPhase::Running => div()
            .size(px(7.))
            .flex_shrink_0()
            .rounded_full()
            .bg(cx.theme().success)
            .into_any_element(),
        TaskPhase::Starting | TaskPhase::Stopping => Spinner::new().small().into_any_element(),
    }
}

/// Header of a group (service or task): play, name, summary, run
/// options, "Include in Start all" checkbox, restart, stop-all, and the accordion chevron at the
/// far right. Only the play button starts something — the row itself is not a
/// click target. `start` / `options` / `start_all` are `Some` for services only (restart too:
/// only services start again). Optional items simply come and go: nothing is
/// padded, and the play button is always the first item.
#[allow(clippy::too_many_arguments)]
fn group_header(
    actions: &PanelActions,
    id: SharedString,
    key: &str,
    name: String,
    instances: &[&RunningTask],
    launching: bool,
    open: bool,
    start: Option<AppAction>,
    options: bool,
    start_all: Option<bool>,
    restart_required: bool,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let muted = cx.theme().muted_foreground;
    let toggle_key = key.to_string();
    let stop_key = key.to_string();
    let restart_key = key.to_string();
    let start_all_key = key.to_string();
    let start_all_app = actions.app.clone();
    let options_key = key.to_string();
    let on_options = actions.act(Box::new(move |this, window, cx| {
        this.edit_service_options(&options_key, window, cx)
    }));
    let on_toggle = actions.act(Box::new(move |this, _, cx| {
        this.toggle_java_group(&toggle_key, cx)
    }));
    let on_stop = actions.act(Box::new(move |this, _, cx| {
        this.stop_java_group(&stop_key, cx)
    }));
    let on_restart = actions.act(Box::new(move |this, _, cx| {
        this.restart_java_group(&restart_key, cx)
    }));
    let can_restart = start.is_some();
    let on_start = start.map(|f| actions.act(f));
    let running = !instances.is_empty();
    let summary = group_summary(instances);
    let busy = GroupBusy::of(instances, launching);
    plain_row(SharedString::from(format!("{id}-row")))
        .gap_1()
        .when_some(on_start, |row, on_start| {
            row.child(
                Button::new(id.clone())
                    .ghost()
                    .cursor_pointer()
                    .xsmall()
                    .icon(LucideIcon::Play)
                    .loading(busy.starting)
                    .tooltip("Start")
                    .on_click(move |e, window, cx| on_start(e, window, cx)),
            )
        })
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(div().truncate().child(name))
                .when(running, |col| {
                    col.child(div().text_xs().text_color(muted).child(summary))
                }),
        )
        .when(options, |row| {
            row.child(
                Button::new(SharedString::from(format!("{id}-options")))
                    .ghost()
                    .cursor_pointer()
                    .xsmall()
                    .icon(LucideIcon::Settings)
                    .tooltip("Run options: VM options, arguments, profiles, multiple instances")
                    .on_click(move |e, window, cx| on_options(e, window, cx)),
            )
        })
        .when_some(start_all, |row, on| {
            row.child(
                Checkbox::new(SharedString::from(format!("{id}-start-all")))
                    .small()
                    .checked(on)
                    .tooltip("Include in Start all")
                    .cursor_pointer()
                    .on_click(move |checked: &bool, _, cx| {
                        let on = *checked;
                        _ = start_all_app.update(cx, |this, cx| {
                            this.set_java_start_all(&start_all_key, on, cx)
                        });
                    }),
            )
        })
        .when(running && can_restart && restart_required, |row| {
            row.child(
                Button::new(SharedString::from(format!("{id}-restart-required")))
                    .ghost()
                    .cursor_pointer()
                    .xsmall()
                    .icon(LucideIcon::TriangleAlert)
                    .tooltip("Restart required: the environment changed since it started")
                    .on_click({
                        let restart_key = key.to_string();
                        let on = actions.act(Box::new(move |this, _, cx| {
                            this.restart_java_group(&restart_key, cx)
                        }));
                        move |e, window, cx| on(e, window, cx)
                    }),
            )
        })
        .when(running && can_restart, |row| {
            row.child(
                Button::new(SharedString::from(format!("{id}-restart")))
                    .ghost()
                    .cursor_pointer()
                    .xsmall()
                    .icon(LucideIcon::RotateCw)
                    .loading(busy.restarting)
                    .tooltip("Restart")
                    .on_click(move |e, window, cx| on_restart(e, window, cx)),
            )
        })
        .when(running, |row| {
            row.child(
                Button::new(SharedString::from(format!("{id}-stop")))
                    .ghost()
                    .cursor_pointer()
                    .xsmall()
                    .icon(LucideIcon::CircleX)
                    .loading(busy.stopping)
                    .tooltip("Stop all instances")
                    .on_click(move |e, window, cx| on_stop(e, window, cx)),
            )
            .child(
                Button::new(SharedString::from(format!("{id}-toggle")))
                    .ghost()
                    .cursor_pointer()
                    .xsmall()
                    .icon(if open {
                        LucideIcon::ChevronDown
                    } else {
                        LucideIcon::ChevronRight
                    })
                    .tooltip(if open {
                        "Hide instances"
                    } else {
                        "Show instances"
                    })
                    .on_click(move |e, window, cx| on_toggle(e, window, cx)),
            )
        })
        .test_support()
}

/// One running instance under its group header.
fn instance_row(
    actions: &PanelActions,
    task: &RunningTask,
    can_restart: bool,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let muted = cx.theme().muted_foreground;
    let id = task.id;
    let on_focus = actions.act(Box::new(move |this, window, cx| {
        this.focus_java_task(id, window, cx)
    }));
    let on_stop = actions.act(Box::new(move |this, _, cx| this.stop_java_task(id, cx)));
    let on_restart = actions.act(Box::new(move |this, _, cx| this.restart_java_task(id, cx)));
    let detail: Vec<String> = [
        task.port.map(|p| format!(":{p}")),
        task.mem.map(|mem| match task.cpu {
            Some(cpu) => format!("{} · {cpu}%", crate::resources::fmt_bytes(mem)),
            None => crate::resources::fmt_bytes(mem),
        }),
    ]
    .into_iter()
    .flatten()
    .collect();
    menu_row(SharedString::from(format!("java-running-{id}")), cx)
        .pl_6()
        .gap_1()
        .on_click(move |e, window, cx| on_focus(e, window, cx))
        .child(phase_mark(task.phase, cx))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(div().truncate().child(task.title.clone()))
                .when(!detail.is_empty(), |col| {
                    col.child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(muted)
                            .child(detail.join(" · ")),
                    )
                }),
        )
        .when(can_restart, |row| {
            row.child(
                Button::new(SharedString::from(format!("java-running-restart-{id}")))
                    .ghost()
                    .cursor_pointer()
                    .xsmall()
                    .icon(LucideIcon::RotateCw)
                    .loading(task.restarting)
                    .tooltip("Restart")
                    .on_click(move |e, window, cx| {
                        cx.stop_propagation();
                        on_restart(e, window, cx)
                    }),
            )
        })
        .child(
            Button::new(SharedString::from(format!("java-running-stop-{id}")))
                .ghost()
                .cursor_pointer()
                .xsmall()
                .icon(LucideIcon::CircleX)
                .loading(task.phase == TaskPhase::Stopping && !task.restarting)
                .tooltip("Stop")
                .on_click(move |e, window, cx| {
                    cx.stop_propagation();
                    on_stop(e, window, cx)
                }),
        )
        .test_support()
}

#[allow(clippy::too_many_arguments)]
fn services_section(
    actions: &PanelActions,
    running: &[RunningTask],
    services: &[Service],
    skip_start_all: &HashSet<String>,
    expanded: &HashSet<String>,
    launching: &HashSet<String>,
    stale: &HashSet<String>,
    section_open: bool,
    cx: &mut App,
) -> AnyElement {
    let mut tools = Vec::new();
    if !services.is_empty() {
        tools.push(tool_button(
            "java-start-all",
            LucideIcon::Play,
            "Start all",
            actions.act(Box::new(|this, window, cx| {
                this.start_all_java_services(window, cx)
            })),
        ));
    }
    if !running.is_empty() {
        tools.push(tool_button(
            "java-stop-all",
            LucideIcon::CircleX,
            "Stop all",
            actions.act(Box::new(|this, window, cx| {
                this.stop_java_tasks(window, cx)
            })),
        ));
    }
    if !services.is_empty() {
        tools.push(tool_button(
            "java-global-env",
            LucideIcon::Settings,
            "Global variables: environment passed to every service",
            actions.act(Box::new(|this, window, cx| {
                this.edit_global_env(window, cx)
            })),
        ));
    }
    let header = section_header(
        actions,
        "java-section-services",
        "Services",
        section_open,
        tools,
        cx,
    );
    let groups = group_running(running);
    let service_keys: Vec<String> = services.iter().map(Service::group_key).collect();
    // Tasks that are not services (`mvn clean`, run configurations).
    let task_groups: Vec<&(String, Vec<&RunningTask>)> = groups
        .iter()
        .filter(|(key, _)| !service_keys.contains(key))
        .collect();
    let has_running = |svc: &Service| groups.iter().any(|(k, _)| *k == svc.group_key());
    // A test service shows only when its project's Tests row is open (or it runs).
    let shown =
        |svc: &Service| !svc.test || expanded.contains(&svc.tests_key()) || has_running(svc);
    let first_of_project = |i: usize| i == 0 || services[i - 1].project != services[i].project;
    let first_test = |i: usize| services[i].test && (first_of_project(i) || !services[i - 1].test);
    // Closes the open list, so the next section's header does not run into it.
    let border = cx.theme().border;
    let body = v_flex()
        .w_full()
        .gap_1()
        .py_1()
        .border_b_1()
        .border_color(border)
        .when(!services.is_empty(), |col| {
            col.child(menu_heading("Checkbox = include in Start all", cx))
                .children(services.iter().enumerate().map(|(i, svc)| {
                    // Services are sorted by project: a heading where it changes.
                    let heading = first_of_project(i).then(|| menu_heading(svc.project_name(), cx));
                    // The accordion row that opens the project's test mains.
                    let tests_row = first_test(i).then(|| {
                        let tests_key = svc.tests_key();
                        let count = services
                            .iter()
                            .filter(|s| s.test && s.project == svc.project)
                            .count();
                        let open = expanded.contains(&tests_key);
                        let on_toggle = actions.act(Box::new(move |this, _, cx| {
                            this.toggle_java_group(&tests_key, cx)
                        }));
                        plain_row(SharedString::from(format!("java-tests-{i}")))
                            .child(
                                Button::new(SharedString::from(format!("java-tests-{i}-toggle")))
                                    .ghost()
                                    .cursor_pointer()
                                    .xsmall()
                                    .icon(if open {
                                        LucideIcon::ChevronDown
                                    } else {
                                        LucideIcon::ChevronRight
                                    })
                                    .label(format!("Tests ({count})"))
                                    .tooltip(if open {
                                        "Hide test classes"
                                    } else {
                                        "Show test classes"
                                    })
                                    .on_click(move |e, window, cx| on_toggle(e, window, cx)),
                            )
                            .test_support()
                    });
                    let visible = shown(svc);
                    let key = svc.group_key();
                    let instances: Vec<&RunningTask> = groups
                        .iter()
                        .find(|(k, _)| *k == key)
                        .map(|(_, list)| list.clone())
                        .unwrap_or_default();
                    let open = expanded.contains(&key) && !instances.is_empty();
                    let header = group_header(
                        actions,
                        SharedString::from(format!("java-service-{i}")),
                        &key,
                        svc.name().to_string(),
                        &instances,
                        launching.contains(&key),
                        open,
                        Some(Box::new(move |this, window, cx| {
                            this.run_java_service(i, window, cx)
                        })),
                        true,
                        (!svc.test).then(|| !skip_start_all.contains(&key)),
                        stale.contains(&key),
                        cx,
                    );
                    v_flex()
                        .children(heading)
                        .children(tests_row)
                        .when(visible, |col| {
                            col.child(div().when(svc.test, |d| d.pl_4()).child(header))
                                .when(open, |col| {
                                    col.children(
                                        instances
                                            .iter()
                                            .map(|task| instance_row(actions, task, true, cx)),
                                    )
                                })
                        })
                }))
        })
        .when(!task_groups.is_empty(), |col| {
            col.child(menu_heading("Tasks", cx))
                .children(task_groups.iter().enumerate().map(|(j, (key, list))| {
                    let open = expanded.contains(key);
                    let name = list[0].name.clone();
                    let header = group_header(
                        actions,
                        SharedString::from(format!("java-task-group-{j}")),
                        key,
                        name,
                        list,
                        launching.contains(key),
                        open,
                        None,
                        false,
                        None,
                        false,
                        cx,
                    );
                    v_flex().child(header).when(open, |col| {
                        col.children(
                            list.iter()
                                .map(|task| instance_row(actions, task, false, cx)),
                        )
                    })
                }))
        });
    v_flex()
        .w_full()
        .child(header)
        .when(section_open, |col| col.child(body))
        .into_any_element()
}

fn build_section_id(tool: Tool) -> &'static str {
    match tool {
        Tool::Maven => "java-section-maven",
        Tool::Gradle => "java-section-gradle",
    }
}

fn build_section(
    actions: &PanelActions,
    tool: Tool,
    builds: &[(usize, &Build)],
    runs: &[crate::config::RunConfig],
    open: bool,
    cx: &mut App,
) -> AnyElement {
    let (title, reload_id, clean_id) = match tool {
        Tool::Maven => ("Maven", "java-reload-maven", "java-clean-maven"),
        Tool::Gradle => ("Gradle", "java-reload-gradle", "java-clean-gradle"),
    };
    let mut tools = vec![
        tool_button(
            reload_id,
            LucideIcon::RotateCw,
            "Reload project: re-read the build files and import again",
            actions.act(Box::new(|this, window, cx| {
                this.reload_java_projects(window, cx)
            })),
        ),
        tool_button(
            clean_id,
            LucideIcon::Trash,
            "Clean index…: delete the Java language server's index and restart it",
            actions.act(Box::new(|this, window, cx| {
                this.offer_clean_java_workspace(window, cx)
            })),
        ),
    ];
    if tool == Tool::Maven {
        tools.push(tool_button(
            "java-maven-options",
            LucideIcon::Settings,
            "Maven settings…: user settings file and local repository",
            actions.act(Box::new(|this, window, cx| {
                this.edit_maven_options(window, cx)
            })),
        ));
    }
    let header = section_header(actions, build_section_id(tool), title, open, tools, cx);
    // Closes the open list, so the next section's header does not run into it.
    let border = cx.theme().border;
    let body = v_flex()
        .w_full()
        .gap_1()
        .py_1()
        .border_b_1()
        .border_color(border)
        .children(builds.iter().map(|(b, build)| {
            let b = *b;
            let heading = build
                .root
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            let on_add = actions.act(Box::new(move |this, window, cx| {
                this.add_run_config(b, window, cx)
            }));
            v_flex()
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .child(menu_heading(heading, cx))
                        .child(
                            Button::new(SharedString::from(format!("java-config-add-{b}")))
                                .ghost()
                                .cursor_pointer()
                                .xsmall()
                                .icon(LucideIcon::Plus)
                                .tooltip("New run configuration")
                                .on_click(move |e, window, cx| on_add(e, window, cx)),
                        ),
                )
                .children(build.tasks.iter().enumerate().map(|(t, task)| {
                    let on_run = actions.act(Box::new(move |this, window, cx| {
                        this.run_java_task(b, t, window, cx)
                    }));
                    menu_row(SharedString::from(format!("java-task-{b}-{t}")), cx)
                        .on_click(move |e, window, cx| on_run(e, window, cx))
                        .child(task.label.clone())
                        .test_support()
                }))
                .children(
                    runs.iter()
                        .enumerate()
                        .filter(|(_, r)| r.root == build.root)
                        .map(|(i, run)| {
                            let on_run = actions.act(Box::new(move |this, window, cx| {
                                this.run_java_config(i, window, cx)
                            }));
                            let on_del = actions
                                .act(Box::new(move |this, _, cx| this.remove_run_config(i, cx)));
                            menu_row(SharedString::from(format!("java-config-{i}")), cx)
                                .on_click(move |e, window, cx| on_run(e, window, cx))
                                .child(Icon::new(LucideIcon::Play).small())
                                .child(div().flex_1().min_w_0().truncate().child(run.name.clone()))
                                .child(
                                    Button::new(SharedString::from(format!("java-config-del-{i}")))
                                        .ghost()
                                        .cursor_pointer()
                                        .xsmall()
                                        .icon(LucideIcon::Trash)
                                        .tooltip("Delete configuration")
                                        .on_click(move |e, window, cx| {
                                            cx.stop_propagation();
                                            on_del(e, window, cx)
                                        }),
                                )
                                .test_support()
                        }),
                )
        }));
    v_flex()
        .w_full()
        .child(header)
        .when(open, |col| col.child(body))
        .into_any_element()
}

impl IsengardApp {
    /// Footer "Spaces: N" / "Tab Size: N": a popover to pick this project's tab
    /// size (2 / 4 / 8). The pick is saved per project and applied to its open
    /// tabs; existing text is not reindented.
    pub(super) fn indent_button(
        &self,
        path: PathBuf,
        indent: TabSize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = if indent.hard_tabs {
            format!("Tab Size: {}", indent.tab_size)
        } else {
            format!("Spaces: {}", indent.tab_size)
        };
        let app = cx.entity().downgrade();
        let current = indent.tab_size;
        Popover::new("indent-menu")
            .anchor(Anchor::BottomRight)
            .open(self.indent_menu_open)
            .on_open_change(cx.listener(|this, open, window, cx| {
                this.indent_menu_open = *open;
                if !*open {
                    this.focus_active_editor(window, cx);
                }
                cx.notify();
            }))
            .trigger(
                Button::new("status-indent")
                    .ghost()
                    .cursor_pointer()
                    .xsmall()
                    .label(label)
                    .tooltip("Tab size for this project"),
            )
            .content(move |_state: &mut PopoverState, _, cx| {
                let popover = cx.weak_entity();
                let mut col = v_flex()
                    .w(px(200.))
                    .gap_1()
                    .child(menu_heading("Tab size for this project", cx));
                for size in [2usize, 4, 8] {
                    let (app, popover, path) = (app.clone(), popover.clone(), path.clone());
                    col = col.child(
                        menu_row(SharedString::from(format!("indent-{size}")), cx)
                            .child(
                                div()
                                    .size_4()
                                    .flex_shrink_0()
                                    .when(size == current, |d| d.child(Icon::new(IconName::Check))),
                            )
                            .child(format!("{size} spaces"))
                            .on_click(move |_, window, cx| {
                                if let Some(p) = popover.upgrade() {
                                    p.update(cx, |p, cx| p.dismiss(window, cx));
                                }
                                _ = app.update(cx, |this, cx| {
                                    this.set_project_tab_size(&path, size as u32, cx)
                                });
                            })
                            .test_support(),
                    );
                }
                col
            })
            .into_any_element()
    }
}
