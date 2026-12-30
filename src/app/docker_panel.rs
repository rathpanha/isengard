//! The sidebar's Docker view: every container of the machine, grouped by
//! compose project, with Start / Stop per row and for all of them.
use super::java_panel::{menu_heading, plain_row};
use super::*;
use crate::docker::{self, Container, Op};
use gpui_kit::component::Disableable;
use gpui_kit::component::spinner::Spinner;
use std::collections::HashSet;
use std::time::Duration;

/// How often the visible view re-reads the list.
const REFRESH_EVERY: Duration = Duration::from_secs(3);

pub(super) struct DockerView {
    /// The `docker` to run; tests point it at a script.
    pub(super) program: PathBuf,
    pub(super) containers: Vec<Container>,
    /// Why the last listing failed.
    error: Option<String>,
    /// A first answer arrived, so an empty list means "no containers".
    loaded: bool,
    /// Containers a Start / Stop is running for.
    busy: HashSet<String>,
    /// The Start all / Stop all in flight.
    all: Option<Op>,
    /// The Refresh button was pressed and its list is not in yet.
    refreshing: bool,
    /// Bumped per list request and action, so a stale list is dropped.
    generation: u64,
    /// Lists still being read (the poll waits for them).
    listing: usize,
    polling: bool,
}

impl Default for DockerView {
    fn default() -> Self {
        Self {
            // No test may reach the real engine unless it says which program.
            program: PathBuf::from(if cfg!(test) {
                "isengard-test-no-docker"
            } else {
                "docker"
            }),
            containers: Vec::new(),
            error: None,
            loaded: false,
            busy: HashSet::new(),
            all: None,
            refreshing: false,
            generation: 0,
            listing: 0,
            polling: false,
        }
    }
}

impl DockerView {
    fn apply(&mut self, listed: Result<Vec<Container>, String>) {
        self.loaded = true;
        self.refreshing = false;
        match listed {
            Ok(containers) => {
                self.containers = containers;
                self.error = None;
            }
            Err(error) => {
                self.containers.clear();
                self.error = Some(error);
            }
        }
    }
}

impl IsengardApp {
    pub(super) fn on_show_docker(
        &mut self,
        _: &ShowDocker,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workspace.is_empty() {
            return;
        }
        self.sidebar_view = SidebarView::Docker;
        self.sidebar_visible = true;
        self.refresh_docker(cx);
        self.persist_session(cx);
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn refresh_docker(&mut self, cx: &mut Context<Self>) {
        self.docker.generation += 1;
        self.docker.listing += 1;
        let generation = self.docker.generation;
        let program = self.docker.program.clone();
        let listed = cx.background_spawn(async move { docker::list(&program) });
        cx.spawn(async move |this, cx| {
            let listed = listed.await;
            _ = this.update(cx, |this, cx| {
                this.docker.listing -= 1;
                if this.docker.generation == generation {
                    this.docker.apply(listed);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn docker_view_shown(&self) -> bool {
        self.file_tree.is_open() && self.sidebar_visible && self.sidebar_view == SidebarView::Docker
    }

    /// Started by the view's paint, so every way of getting there (strip
    /// button, restored session, sidebar un-minimized) refreshes. Ends once the
    /// view is gone; reads nothing while the window is inactive.
    fn ensure_docker_poll(&mut self, cx: &mut Context<Self>) {
        if self.docker.polling {
            return;
        }
        self.docker.polling = true;
        cx.spawn(async move |this, cx| {
            loop {
                let shown = this.update(cx, |this, cx| {
                    if !this.docker_view_shown() {
                        this.docker.polling = false;
                        return false;
                    }
                    if this.window_active && this.docker.listing == 0 {
                        this.refresh_docker(cx);
                    }
                    true
                });
                if !matches!(shown, Ok(true)) {
                    break;
                }
                cx.background_executor().timer(REFRESH_EVERY).await;
            }
        })
        .detach();
    }

    /// Start or stop one container, or (`id == None`) every one it applies to.
    fn docker_act(
        &mut self,
        op: Op,
        id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let all = id.is_none();
        let ids: Vec<String> = match id {
            Some(id) => vec![id],
            None => self
                .docker
                .containers
                .iter()
                .filter(|c| op.applies_to(c) && !self.docker.busy.contains(&c.id))
                .map(|c| c.id.clone())
                .collect(),
        };
        if ids.is_empty() {
            return;
        }
        if all {
            self.docker.all = Some(op);
        }
        self.docker.busy.extend(ids.iter().cloned());
        cx.notify();
        let program = self.docker.program.clone();
        // The list is read with the action, so a row never shows its old state
        // with the spinner already gone.
        let task = cx.background_spawn({
            let ids = ids.clone();
            async move {
                let result = docker::act(&program, op, &ids);
                (result, docker::list(&program))
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let (result, listed) = task.await;
            _ = this.update_in(cx, |this, window, cx| {
                for id in &ids {
                    this.docker.busy.remove(id);
                }
                if all {
                    this.docker.all = None;
                }
                this.docker.generation += 1;
                this.docker.apply(listed);
                if let Err(error) = result {
                    notify_error(error, window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_docker_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.ensure_docker_poll(cx);
        let view = &self.docker;
        let muted = cx.theme().muted_foreground;
        let message = |text: String| {
            div()
                .id("docker-message")
                .px_2()
                .py_2()
                .text_sm()
                .text_color(muted)
                .child(text)
                .test_support()
                .into_any_element()
        };
        let mut body: Vec<AnyElement> = Vec::new();
        if let Some(error) = &view.error {
            body.push(message(error.clone()));
        } else if !view.loaded {
            body.push(div().p_2().child(Spinner::new().small()).into_any_element());
        } else if view.containers.is_empty() {
            body.push(message("No containers".to_string()));
        }
        let mut heading: Option<Option<&str>> = None;
        for (i, container) in view.containers.iter().enumerate() {
            let project = container.project.as_deref();
            if heading != Some(project) {
                heading = Some(project);
                body.push(
                    menu_heading(project.unwrap_or("Other").to_string(), cx).into_any_element(),
                );
            }
            body.push(self.docker_row(i, container, cx));
        }

        let any = |op: Op| view.containers.iter().any(|c| op.applies_to(c));
        let all_button = |id: &'static str, icon, tip: &'static str, op: Op| {
            let off = view.all.is_some() || !any(op);
            Button::new(id)
                .ghost()
                .small()
                .icon(icon)
                .tooltip(tip)
                .loading(view.all == Some(op))
                .disabled(off)
                .when(!off, |b| b.cursor_pointer())
                .on_click(
                    cx.listener(move |this, _, window, cx| this.docker_act(op, None, window, cx)),
                )
        };
        let toolbar = h_flex()
            .flex_none()
            .child(all_button(
                "docker-start-all",
                LucideIcon::Play,
                "Start all",
                Op::Start,
            ))
            .child(all_button(
                "docker-stop-all",
                LucideIcon::CircleX,
                "Stop all",
                Op::Stop,
            ))
            .child(
                Button::new("docker-refresh")
                    .ghost()
                    .cursor_pointer()
                    .small()
                    .icon(LucideIcon::RefreshCw)
                    .tooltip("Refresh")
                    .loading(view.refreshing)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.docker.refreshing = true;
                        this.refresh_docker(cx);
                        cx.notify();
                    })),
            );
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .w_full()
                    .h(px(theme::PANEL_HEADER_ROW_H))
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .px_1()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(div().px_2().text_sm().child("Containers"))
                    .child(toolbar),
            )
            .child(
                div().flex_1().min_h_0().child(
                    v_flex()
                        .size_full()
                        .py_1()
                        .children(body)
                        .overflow_y_scrollbar(),
                ),
            )
            .into_any_element()
    }

    /// State dot, name over `image · status`, and Start or Stop.
    fn docker_row(&self, i: usize, container: &Container, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let dot = match container.state.as_str() {
            "running" => cx.theme().success,
            "paused" | "restarting" => cx.theme().warning,
            _ => muted.opacity(0.5),
        };
        let busy = self.docker.busy.contains(&container.id);
        let button = [Op::Stop, Op::Start]
            .into_iter()
            .find(|op| op.applies_to(container))
            .map(|op| {
                let (id, icon, tip) = match op {
                    Op::Start => ("docker-start", LucideIcon::Play, "Start"),
                    Op::Stop => ("docker-stop", LucideIcon::CircleX, "Stop"),
                };
                let off = busy || self.docker.all.is_some();
                let container_id = container.id.clone();
                Button::new(SharedString::from(format!("{id}-{i}")))
                    .ghost()
                    .xsmall()
                    .icon(icon)
                    .tooltip(tip)
                    .loading(busy)
                    .disabled(off)
                    .when(!off, |b| b.cursor_pointer())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.docker_act(op, Some(container_id.clone()), window, cx)
                    }))
            });
        plain_row(SharedString::from(format!("docker-row-{i}")))
            .child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(dot))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().child(container.short_name().to_string()))
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(muted)
                            .child(format!("{} · {}", container.image, container.status)),
                    ),
            )
            .children(button)
            .test_support()
            .into_any_element()
    }
}
