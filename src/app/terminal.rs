//! Bottom integrated terminal: show/hide, create, multi-root cwd.
use super::java_panel::menu_row;
use super::terminal_cwd::TerminalCwdPicker;
use super::*;
use crate::terminal::pty::interactive_shell;
use gpui_kit::component::Icon;
use gpui_kit::component::switch::Switch as SwitchControl;

impl IsengardApp {
    pub(super) fn on_toggle_terminal(
        &mut self,
        _: &ToggleTerminal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.terminal.read(cx).is_visible() {
            self.terminal.update(cx, |term, cx| term.hide(cx));
            self.persist_session(cx);
            self.focus_active_editor(window, cx);
            cx.notify();
            return;
        }
        self.open_terminal(window, cx);
    }

    pub(super) fn on_new_terminal(
        &mut self,
        _: &NewTerminal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.create_terminal(window, cx);
    }

    pub(super) fn on_choose_terminal_shell(
        &mut self,
        _: &ChooseTerminalShell,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self.config.terminal_shell.clone();
        let shells = crate::terminal::pty::available_shells();
        let custom = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Path to a shell, e.g. C:\\Program Files\\Git\\bin\\bash.exe")
                .default_value(
                    current
                        .as_ref()
                        .filter(|c| !shells.iter().any(|s| &s.program == *c))
                        .cloned()
                        .unwrap_or_default(),
                )
        });
        let app = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, window, cx| {
            let sound_on = app
                .upgrade()
                .is_none_or(|a| a.read(cx).config.terminal_failure_sound);
            let sound_app = app.clone();
            let mute = cx.theme().muted_foreground;
            let border = cx.theme().border;
            let row = |id: String, label: String, program: Option<String>| {
                let selected = program == current;
                let app = app.clone();
                menu_row(SharedString::from(id), cx)
                    .on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        _ = app.update(cx, |this, cx| {
                            this.save_terminal_shell(program.clone(), window, cx)
                        });
                    })
                    // Fixed slot so labels line up whether or not a row is ticked.
                    .child(div().size_4().flex_none().when(selected, |d| {
                        d.child(Icon::new(LucideIcon::Check).small())
                    }))
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .test_support()
            };
            let (app_ok, custom_ok) = (app.clone(), custom.clone());
            center_dialog(
                dialog
                    .title("Terminal settings")
                    .child(
                        v_flex()
                            .gap_3()
                            .min_w(px(420.))
                            .child(
                                v_flex()
                                    .gap_1()
                                    .child(row(
                                        "terminal-shell-auto".into(),
                                        "System default".into(),
                                        None,
                                    ))
                                    .children(shells.iter().enumerate().map(|(i, s)| {
                                        row(
                                            format!("terminal-shell-{i}"),
                                            format!("{} — {}", s.label, s.program),
                                            Some(s.program.clone()),
                                        )
                                    })),
                            )
                            .child(
                                v_flex()
                                    .gap_1()
                                    .child(div().text_sm().child("Other (path or command)"))
                                    .child(Input::new(&custom).w_full())
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(mute)
                                            .child("Applies to new terminal tabs. Services keep their own shell."),
                                    ),
                            )
                            .child(
                                div().pt_3().border_t_1().border_color(border).child(
                                    SwitchControl::new("terminal-failure-sound")
                                        .checked(sound_on)
                                        .label("Play a sound when a command fails")
                                        .cursor_pointer()
                                        .on_click(move |on, _, cx| {
                                            let on = *on;
                                            _ = sound_app.update(cx, |this, cx| {
                                                this.save_terminal_failure_sound(on, cx)
                                            });
                                        }),
                                ),
                            ),
                    )
                    .footer(
                        DialogFooter::new()
                            .gap_2()
                            .child(
                                Button::new("terminal-shell-cancel")
                                    .cursor_pointer()
                                    .outline()
                                    .label("Cancel")
                                    .on_click(|_, window, cx| window.close_dialog(cx)),
                            )
                            .child(
                                Button::new("terminal-shell-save")
                                    .cursor_pointer()
                                    .primary()
                                    .label("Use path")
                                    .on_click(move |_, window, cx| {
                                        let text = custom_ok.read(cx).value().trim().to_string();
                                        if text.is_empty() {
                                            return;
                                        }
                                        window.close_dialog(cx);
                                        _ = app_ok.update(cx, |this, cx| {
                                            this.save_terminal_shell(Some(text), window, cx)
                                        });
                                    }),
                            ),
                    ),
                window,
            )
        });
    }

    /// Store the shell for new terminal tabs (`None` → system default).
    /// A path that does not exist is refused.
    pub(super) fn save_terminal_shell(
        &mut self,
        shell: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(program) = &shell
            && interactive_shell(Some(program)) != *program
        {
            return notify_warning(format!("Shell not found: {program}"), window, cx);
        }
        if shell == self.config.terminal_shell {
            return;
        }
        self.config.terminal_shell = shell.clone();
        self.config.save();
        self.terminal.update(cx, |term, _| term.set_shell(shell));
        notify_success("Terminal shell saved — applies to new tabs", window, cx);
        cx.notify();
    }

    /// Turn the failed-command sound in terminal tabs on or off (applies at once).
    pub(super) fn save_terminal_failure_sound(&mut self, on: bool, cx: &mut Context<Self>) {
        if on == self.config.terminal_failure_sound {
            return;
        }
        self.config.terminal_failure_sound = on;
        self.config.save();
        self.terminal
            .update(cx, |term, _| term.set_failure_sound(on));
        cx.notify();
    }

    pub(super) fn on_terminal_tabs_changed(
        &mut self,
        _: &TerminalTabsChanged,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.persist_session(cx);
        let orphaned = self
            .terminal
            .update(cx, |term, _| term.take_orphaned_focus());
        // Also when the list just switched to is empty.
        if orphaned || self.terminal.read(cx).focus_handle(cx).is_none() {
            self.focus_active_editor(window, cx);
        }
        cx.notify();
    }

    /// Close × on a terminal tab: ask first when it still runs something, and
    /// stop that program when the tab goes.
    pub(super) fn on_close_terminal_tab(
        &mut self,
        action: &crate::terminal::panel::CloseTerminalTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = action.id;
        if !self.terminal.read(cx).tab_is_busy(id) {
            return self.close_terminal_tab(id, window, cx);
        }
        self.open_choice_dialog(
            "Close terminal?",
            "A program is still running in this terminal (a service, for example). \
             Closing it will stop the program.",
            "Stop & Close",
            "Keep Running",
            move |this, window, cx| this.close_terminal_tab(id, window, cx),
            |_, _, _| {},
            window,
            cx,
        );
    }

    pub(super) fn close_terminal_tab(
        &mut self,
        id: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.terminal
            .update(cx, |term, cx| term.close_tab(id, window, cx));
        self.on_terminal_tabs_changed(&TerminalTabsChanged, window, cx);
    }

    /// Show the panel: restore existing sessions without asking, or create the first.
    pub(super) fn open_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.terminal.read(cx).has_sessions() {
            self.terminal.update(cx, |term, cx| term.show(window, cx));
            self.persist_session(cx);
            cx.notify();
            return;
        }
        self.create_terminal(window, cx);
    }

    /// Always spawn a new terminal tab (asks for root when multi-root).
    pub(super) fn create_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let folders = self.panel_roots();
        if folders.len() > 1 {
            self.pick_terminal_cwd(folders, false, window, cx);
            return;
        }
        let cwd = crate::terminal::pty::default_cwd(&folders);
        self.add_terminal_in(cwd, window, cx);
    }

    pub(super) fn add_terminal_in(
        &mut self,
        cwd: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let result = self
            .terminal
            .update(cx, |term, cx| term.add_session(cwd, window, cx));
        if let Err(err) = result {
            return notify_error(err, window, cx);
        }
        self.persist_session(cx);
        cx.notify();
    }

    /// Dialog listing workspace roots. `hide_on_cancel` is for workspace switches
    /// where the old session cwd is already invalid.
    pub(super) fn pick_terminal_cwd(
        &self,
        folders: Vec<PathBuf>,
        hide_on_cancel: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let app = cx.entity().downgrade();
        let muted = cx.theme().muted_foreground;
        // Create once — the dialog builder may run every paint.
        let picker = cx.new(|cx| TerminalCwdPicker::new(folders, hide_on_cancel, app, cx));
        let picker_for_dialog = picker.clone();
        window.open_dialog(cx, move |dialog, window, _cx| {
            let picker_cancel = picker_for_dialog.clone();
            let picker_open = picker_for_dialog.clone();
            center_dialog(
                dialog
                    .title("Open Terminal in…")
                    .child(
                        v_flex()
                            .gap_2()
                            .w_full()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(muted)
                                    .child(
                                        "Choose a workspace folder for the shell. ↑↓ to move, Enter to open.",
                                    ),
                            )
                            .child(picker_for_dialog.clone()),
                    )
                    .footer(
                        DialogFooter::new()
                            .gap_2()
                            .child(
                                Button::new("terminal-cwd-cancel")
                                    .cursor_pointer()
                                    .outline()
                                    .label("Cancel")
                                    .on_click(move |_, window, cx| {
                                        picker_cancel.update(cx, |picker, cx| {
                                            picker.cancel(window, cx);
                                        });
                                    }),
                            )
                            .child(
                                Button::new("terminal-cwd-open")
                                    .cursor_pointer()
                                    .primary()
                                    .label("Open")
                                    .on_click(move |_, window, cx| {
                                        picker_open.update(cx, |picker, cx| {
                                            picker.confirm(window, cx);
                                        });
                                    }),
                            ),
                    ),
                window,
            )
        });
    }
}
