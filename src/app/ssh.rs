//! SSH Hosts sidebar: aliases from `~/.ssh/config`, click to connect in a
//! terminal tab.
use super::*;
use crate::terminal::pty::TerminalCommand;

impl IsengardApp {
    pub(super) fn on_show_ssh(&mut self, _: &ShowSsh, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.is_empty() {
            return;
        }
        self.sidebar_view = SidebarView::Ssh;
        self.sidebar_visible = true;
        self.reload_ssh_hosts();
        self.persist_session(cx);
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    pub(super) fn reload_ssh_hosts(&mut self) {
        self.ssh_hosts = crate::ssh_hosts::load();
    }

    /// Open the file holding `host`'s entry with its `Host` block selected, so
    /// it can be read and edited (saved like any file).
    pub(super) fn open_ssh_host(
        &mut self,
        host: &crate::ssh_hosts::SshHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_file(&host.file, true, window, cx);
        let Some(state) = self
            .tabs
            .iter()
            .find(|t| t.path == host.file)
            .and_then(|t| t.editor_state())
            .cloned()
        else {
            return;
        };
        let (first, last) = host.lines;
        state.update(cx, |state, cx| {
            let text = state.text();
            let start = text.position_to_offset(&Position {
                line: first as u32,
                character: 0,
            });
            // End of the block's last line (`u32::MAX` clamps to the line end).
            let end = text.position_to_offset(&Position {
                line: last as u32,
                character: u32::MAX,
            });
            state.set_selected_range(start..end, cx);
            state.focus(window, cx);
        });
    }

    /// Open `ssh <alias>` in a new terminal tab (ssh handles keys and prompts).
    pub(super) fn connect_ssh(&mut self, alias: &str, window: &mut Window, cx: &mut Context<Self>) {
        let command = TerminalCommand {
            program: PathBuf::from("ssh"),
            args: vec![alias.to_string()],
            env: Vec::new(),
        };
        let cwd = crate::terminal::pty::default_cwd(self.workspace.folders());
        let title = format!("ssh {alias}");
        let result = self.terminal.update(cx, |term, cx| {
            term.add_command_session(cwd, title, &command, |_, _| {}, window, cx)
        });
        if let Err(err) = result {
            return notify_error(err, window, cx);
        }
        self.persist_session(cx);
        cx.notify();
    }

    pub(super) fn render_ssh_hosts(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        let header = h_flex()
            .w_full()
            .h(px(theme::PANEL_HEADER_ROW_H))
            .flex_none()
            .items_center()
            .justify_between()
            .px_2()
            .border_b_1()
            .border_color(border)
            .child(div().text_sm().text_color(muted).child("SSH Hosts"))
            .child(
                Button::new("ssh-refresh")
                    .ghost()
                    .cursor_pointer()
                    .small()
                    .icon(LucideIcon::RefreshCw)
                    .tooltip("Reload ~/.ssh/config")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.reload_ssh_hosts();
                        cx.notify();
                    })),
            );
        let body = if self.ssh_hosts.is_empty() {
            div()
                .p_3()
                .text_sm()
                .text_color(muted)
                .child("No hosts in ~/.ssh/config")
                .into_any_element()
        } else {
            v_flex()
                .id("ssh-host-list")
                .size_full()
                .overflow_y_scroll()
                .children(self.ssh_hosts.iter().enumerate().map(|(ix, host)| {
                    let (alias, entry) = (host.alias.clone(), host.clone());
                    let target = host.target();
                    ListItem::new(ElementId::Name(SharedString::from(format!(
                        "ssh-host-{ix}"
                    ))))
                    .cursor_pointer()
                    .px_2()
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_1()
                            .items_center()
                            .child(
                                v_flex()
                                    .min_w_0()
                                    .flex_1()
                                    .child(div().truncate().text_sm().child(host.alias.clone()))
                                    .when(!target.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .truncate()
                                                .text_xs()
                                                .text_color(muted)
                                                .child(target),
                                        )
                                    }),
                            )
                            .child(
                                Button::new(ElementId::Name(SharedString::from(format!(
                                    "ssh-connect-{ix}"
                                ))))
                                .ghost()
                                .cursor_pointer()
                                .small()
                                .icon(LucideIcon::SquareTerminal)
                                .tooltip(format!("Connect: ssh {alias}"))
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.connect_ssh(&alias, window, cx);
                                    },
                                )),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_ssh_host(&entry, window, cx);
                    }))
                }))
                .into_any_element()
        };
        v_flex()
            .size_full()
            .child(header)
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }
}
