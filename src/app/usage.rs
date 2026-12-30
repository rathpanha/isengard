//! RAM / CPU readout: sampling loop, status-bar item and its breakdown popover.
use super::*;
use crate::docker::Stat;
use crate::resources::{Bucket, Root, Row, Sampler, Usage, fmt_bytes, fmt_cpu};

/// How often the process table is read.
#[cfg_attr(test, allow(dead_code))]
const SAMPLE_EVERY: Duration = Duration::from_secs(2);

/// Sampling pace while the window is in the background (nobody reads the
/// footer; tabs still collect the pids they own).
#[cfg_attr(test, allow(dead_code))]
const SAMPLE_EVERY_INACTIVE: Duration = Duration::from_secs(10);

/// Pause between `docker stats` reads (each takes about two seconds itself).
#[cfg_attr(test, allow(dead_code))]
const CONTAINERS_EVERY: Duration = Duration::from_secs(5);
#[cfg_attr(test, allow(dead_code))]
const CONTAINERS_EVERY_INACTIVE: Duration = Duration::from_secs(30);

/// One line of the breakdown popover.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct UsageLine {
    pub label: String,
    pub mem: String,
    pub cpu: String,
    pub kind: LineKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LineKind {
    Heading,
    Row,
    Total,
}

/// Hands freed memory back to the OS a moment from now, off the UI thread:
/// for right after something big was dropped.
pub(crate) fn trim_heap_soon(cx: &App) {
    let timer = cx.background_executor().timer(Duration::from_secs(1));
    cx.background_spawn(async move {
        timer.await;
        crate::resources::trim_heap();
    })
    .detach();
}

impl IsengardApp {
    /// Read the process table every few seconds, off the UI thread.
    #[cfg_attr(test, allow(dead_code))]
    pub(super) fn start_usage_sampler(&mut self, cx: &mut Context<Self>) {
        self.start_container_sampler(cx);
        let sampler = Arc::new(parking_lot::Mutex::new(Sampler::new()));
        cx.spawn(async move |this, cx| {
            loop {
                let Ok(roots) = this.update(cx, |this, cx| this.usage_roots(cx)) else {
                    break;
                };
                let sampler = sampler.clone();
                let usage = cx
                    .background_executor()
                    .spawn(async move { sampler.lock().sample(&roots) })
                    .await;
                if this
                    .update(cx, |this, cx| this.set_usage(usage, cx))
                    .is_err()
                {
                    break;
                }
                let active = this
                    .update(cx, |this, _| this.window_active)
                    .unwrap_or(false);
                let pace = if active {
                    SAMPLE_EVERY
                } else {
                    SAMPLE_EVERY_INACTIVE
                };
                cx.background_executor().timer(pace).await;
            }
        })
        .detach();
    }

    /// Its own loop, so the slow `docker stats` never delays the process
    /// table.
    #[cfg_attr(test, allow(dead_code))]
    fn start_container_sampler(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                let Ok(program) = this.update(cx, |this, _| this.docker.program.clone()) else {
                    break;
                };
                let stats = cx
                    .background_executor()
                    .spawn(async move {
                        if crate::docker::engine_running() {
                            // No docker, or no permission: nothing to add.
                            crate::docker::stats(&program).unwrap_or_default()
                        } else {
                            Vec::new()
                        }
                    })
                    .await;
                let Ok(active) = this.update(cx, |this, cx| {
                    this.set_container_usage(stats, cx);
                    this.window_active
                }) else {
                    break;
                };
                let pace = if active {
                    CONTAINERS_EVERY
                } else {
                    CONTAINERS_EVERY_INACTIVE
                };
                cx.background_executor().timer(pace).await;
            }
        })
        .detach();
    }

    pub(super) fn set_container_usage(&mut self, stats: Vec<Stat>, cx: &mut Context<Self>) {
        // Docker counts percent of one core; the readout shows the machine.
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f32;
        self.container_rows = stats
            .into_iter()
            .map(|stat| Row {
                bucket: Bucket::Container(stat.name),
                mem: stat.mem,
                cpu: stat.cpu / cores,
                procs: 0,
                top: None,
                pids: Vec::new(),
            })
            .collect();
        self.set_usage(self.usage.clone(), cx);
    }

    #[cfg_attr(test, allow(dead_code))]
    fn usage_roots(&self, cx: &App) -> Vec<Root> {
        let mut roots = self.terminal.read(cx).usage_roots();
        roots.extend(self.lsp.server_pids().into_iter().map(|(key, pid)| Root {
            bucket: Bucket::Server(key),
            pid,
        }));
        roots
    }

    pub(super) fn set_usage(&mut self, mut usage: Usage, cx: &mut Context<Self>) {
        // The containers come from their own, slower loop.
        usage
            .rows
            .retain(|r| !matches!(r.bucket, Bucket::Container(_)));
        usage.rows.extend(self.container_rows.iter().cloned());
        // Closed popover: the footer shows only the two totals.
        let changed = if self.usage_open {
            usage.signature() != self.usage.signature()
        } else {
            self.usage_footer(&usage) != self.usage_footer(&self.usage)
        };
        self.terminal
            .update(cx, |term, cx| term.set_usage(usage.clone(), cx));
        self.usage = usage;
        if changed {
            cx.notify();
        }
    }

    fn usage_footer(&self, usage: &Usage) -> (String, String) {
        (fmt_bytes(usage.total_mem()), fmt_cpu(usage.total_cpu()))
    }

    /// The breakdown, grouped: editor, language servers, agent, services,
    /// terminals, containers, other, total.
    pub(super) fn usage_lines(&self, cx: &App) -> Vec<UsageLine> {
        let term = self.terminal.read(cx);
        let tasks = term.running_tasks();
        let mut lines: Vec<UsageLine> = Vec::new();
        let mut push = |label: String, kind: LineKind, mem: u64, cpu: f32| {
            let (mem, cpu) = if kind == LineKind::Heading {
                (String::new(), String::new())
            } else {
                (fmt_bytes(mem), fmt_cpu(cpu))
            };
            lines.push(UsageLine {
                label,
                mem,
                cpu,
                kind,
            });
        };
        let group = |pick: &dyn Fn(&Bucket) -> Option<String>| -> Vec<(String, u64, f32)> {
            let mut rows: Vec<(String, u64, f32)> = self
                .usage
                .rows
                .iter()
                .filter_map(|r| Some((pick(&r.bucket)?, r.mem, r.cpu)))
                .collect();
            rows.sort_by(|a, b| a.0.cmp(&b.0));
            rows
        };
        if let Some(row) = self.usage.row(&Bucket::Editor) {
            push("Isengard (UI)".into(), LineKind::Row, row.mem, row.cpu);
        }
        let servers = group(&|b| match b {
            Bucket::Server(key) => Some(key.clone()),
            _ => None,
        });
        if !servers.is_empty() {
            push("Language servers".into(), LineKind::Heading, 0, 0.);
            for (label, mem, cpu) in servers {
                push(format!("  {label}"), LineKind::Row, mem, cpu);
            }
        }
        if let Some(row) = self.usage.row(&Bucket::Agent) {
            push("Agent".into(), LineKind::Row, row.mem, row.cpu);
        }
        let services = group(&|b| match b {
            Bucket::Task(id) => Some(match tasks.iter().find(|t| t.id == *id) {
                Some(t) => match t.port {
                    Some(port) => format!("{} :{port}", t.title),
                    None => t.title.clone(),
                },
                None => term.tab_title(*id).unwrap_or("task").to_string(),
            }),
            _ => None,
        });
        if !services.is_empty() {
            push("Services".into(), LineKind::Heading, 0, 0.);
            for (label, mem, cpu) in services {
                push(format!("  {label}"), LineKind::Row, mem, cpu);
            }
        }
        let terminals: Vec<(String, u64, f32)> = self
            .usage
            .rows
            .iter()
            .filter_map(|r| {
                let Bucket::Shell(id) = r.bucket else {
                    return None;
                };
                let title = term.tab_title(id).unwrap_or("terminal");
                Some((
                    match &r.top {
                        Some(top) => format!("{title} — {top}"),
                        None => title.to_string(),
                    },
                    r.mem,
                    r.cpu,
                ))
            })
            .collect();
        if !terminals.is_empty() {
            push("Terminals".into(), LineKind::Heading, 0, 0.);
            for (label, mem, cpu) in terminals {
                push(format!("  {label}"), LineKind::Row, mem, cpu);
            }
        }
        let containers = group(&|b| match b {
            Bucket::Container(name) => Some(name.clone()),
            _ => None,
        });
        if !containers.is_empty() {
            push("Containers".into(), LineKind::Heading, 0, 0.);
            for (label, mem, cpu) in containers {
                push(format!("  {label}"), LineKind::Row, mem, cpu);
            }
        }
        if let Some(row) = self.usage.row(&Bucket::Other) {
            push("Other".into(), LineKind::Row, row.mem, row.cpu);
        }
        push(
            "Total".into(),
            LineKind::Total,
            self.usage.total_mem(),
            self.usage.total_cpu(),
        );
        lines
    }

    /// Footer item: total RAM · CPU of the editor, everything it started and
    /// the running containers.
    pub(super) fn usage_status(&self, cx: &mut Context<Self>) -> AnyElement {
        let label = if self.usage.rows.is_empty() {
            "RAM …".to_string()
        } else {
            format!(
                "{} · {}",
                fmt_bytes(self.usage.total_mem()),
                fmt_cpu(self.usage.total_cpu())
            )
        };
        // The breakdown is only drawn while the popover is open.
        let lines = if self.usage_open {
            self.usage_lines(cx)
        } else {
            Vec::new()
        };
        Popover::new("usage")
            .anchor(Anchor::BottomRight)
            .open(self.usage_open)
            .on_open_change(cx.listener(|this, open, window, cx| {
                this.usage_open = *open;
                if !*open {
                    this.focus_active_editor(window, cx);
                }
                cx.notify();
            }))
            .trigger(
                Button::new("status-usage")
                    .ghost()
                    .cursor_pointer()
                    .xsmall()
                    .icon(LucideIcon::Cpu)
                    .label(label)
                    .tooltip("RAM and CPU (share of all cores) used by Isengard, what it runs and Docker containers"),
            )
            .content(move |_state: &mut PopoverState, _, cx| {
                let muted = cx.theme().muted_foreground;
                let border = cx.theme().border;
                v_flex()
                    .w(px(380.))
                    .gap_0p5()
                    .children(lines.iter().map(|line| {
                        match line.kind {
                            LineKind::Heading => div()
                                .px_2()
                                .pt_1()
                                .text_xs()
                                .text_color(muted)
                                .child(line.label.clone())
                                .into_any_element(),
                            kind => h_flex()
                                .px_2()
                                .py_0p5()
                                .gap_2()
                                .text_sm()
                                .when(kind == LineKind::Total, |row| {
                                    row.mt_1().pt_1().border_t_1().border_color(border)
                                })
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .child(line.label.clone()),
                                )
                                .child(div().w(px(64.)).text_right().child(line.mem.clone()))
                                .child(
                                    div()
                                        .w(px(40.))
                                        .text_right()
                                        .text_color(muted)
                                        .child(line.cpu.clone()),
                                )
                                .into_any_element(),
                        }
                    }))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: it brings Kit's `test` attribute into scope.
    use crate::resources::{Bucket, Row, Usage, fmt_bytes, fmt_cpu};

    #[test]
    fn total_line_sums_the_rows() {
        let usage = Usage {
            rows: vec![
                Row {
                    bucket: Bucket::Editor,
                    mem: 300 << 20,
                    cpu: 3.,
                    procs: 1,
                    top: None,
                    pids: Vec::new(),
                },
                Row {
                    bucket: Bucket::Shell(1),
                    mem: 700 << 20,
                    cpu: 9.,
                    procs: 3,
                    top: Some("node (next)".into()),
                    pids: Vec::new(),
                },
            ],
        };
        assert_eq!(fmt_bytes(usage.total_mem()), "1000 MB");
        assert_eq!(fmt_cpu(usage.total_cpu()), "12%");
    }
}
