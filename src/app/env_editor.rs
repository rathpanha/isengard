//! Environment variable editing: the table entity shared by the per-service
//! "Run options" dialog and the Global variables dialog, plus the app glue —
//! effective env for a launch, the "Effective environment" preview, the
//! missing-placeholder warning and the "restart required" check.
use super::*;
use crate::env_vars::{self, EnvVar};
use gpui_kit::component::Icon;
use gpui_kit::component::checkbox::Checkbox;

struct Row {
    uid: usize,
    key: Entity<InputState>,
    value: Entity<InputState>,
    enabled: bool,
    secret: bool,
    _subs: Vec<Subscription>,
}

/// Editable table of [`EnvVar`]s (add, edit, delete, enable, mark secret,
/// import, reset). It does not know what the list belongs to, so a later
/// "local overrides" panel can reuse it.
pub(super) struct EnvEditor {
    id: SharedString,
    rows: Vec<Row>,
    next_uid: usize,
    preview: Option<Preview>,
}

impl EnvEditor {
    pub(super) fn new(
        id: &'static str,
        vars: &[EnvVar],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            id: id.into(),
            rows: Vec::new(),
            next_uid: 0,
            preview: None,
        };
        for var in vars {
            this.push_row(var, window, cx);
        }
        this
    }

    /// Show the effective environment under the table (per-service editor).
    pub(super) fn with_preview(
        mut self,
        app: WeakEntity<IsengardApp>,
        module: Option<PathBuf>,
    ) -> Self {
        self.preview = Some(Preview { app, module });
        self
    }

    fn push_row(&mut self, var: &EnvVar, window: &mut Window, cx: &mut Context<Self>) {
        let key = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("NAME")
                .default_value(var.key.clone())
        });
        let value = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("value")
                .default_value(var.value.clone())
        });
        if var.secret {
            value.update(cx, |state, cx| state.set_masked(true, window, cx));
        }
        // Re-validate (and repaint the error line) while typing.
        let subs = [&key, &value]
            .map(|input| {
                cx.subscribe(input, |_, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                })
            })
            .into();
        self.rows.push(Row {
            uid: self.next_uid,
            key,
            value,
            enabled: var.enabled,
            secret: var.secret,
            _subs: subs,
        });
        self.next_uid += 1;
    }

    /// The list as edited. Rows with neither a name nor a value are ignored.
    pub(super) fn vars(&self, cx: &App) -> Vec<EnvVar> {
        self.rows
            .iter()
            .filter_map(|row| {
                let key = row.key.read(cx).value().trim().to_string();
                let value = row.value.read(cx).value().to_string();
                (!key.is_empty() || !value.is_empty()).then_some(EnvVar {
                    key,
                    value,
                    enabled: row.enabled,
                    secret: row.secret,
                })
            })
            .collect()
    }

    /// Why the list cannot be saved (bad or repeated names), if so.
    pub(super) fn error(&self, cx: &App) -> Option<String> {
        env_vars::validate_list(&self.vars(cx), env_vars::host_case_insensitive()).err()
    }

    fn set_all(&mut self, vars: &[EnvVar], window: &mut Window, cx: &mut Context<Self>) {
        self.rows.clear();
        for var in vars {
            self.push_row(var, window, cx);
        }
        cx.notify();
    }

    /// Imported variables replace same-named rows and append the rest.
    fn import(&mut self, incoming: Vec<EnvVar>, window: &mut Window, cx: &mut Context<Self>) {
        let fold = env_vars::host_case_insensitive();
        let mut vars = self.vars(cx);
        for var in incoming {
            let same =
                |v: &EnvVar| v.key.eq_ignore_ascii_case(&var.key) && fold || v.key == var.key;
            match vars.iter_mut().find(|v| same(v)) {
                Some(slot) => *slot = var,
                None => vars.push(var),
            }
        }
        self.set_all(&vars, window, cx);
    }

    fn import_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let parsed = env_vars::parse_dotenv(text);
        let (count, skipped) = (parsed.vars.len(), parsed.skipped.len());
        self.import(parsed.vars, window, cx);
        let mut message = format!("Imported {count} variable(s)");
        if skipped > 0 {
            message.push_str(&format!(
                ", skipped {skipped} line(s) that are not KEY=VALUE"
            ));
        }
        notify_success(message, window, cx);
    }

    fn pick_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import".into()),
        });
        cx.spawn_in(window, async move |this, window| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(file) = paths.into_iter().next() else {
                return;
            };
            this.update_in(window, |this, window, cx| {
                match std::fs::read_to_string(&file) {
                    Ok(text) => this.import_text(&text, window, cx),
                    Err(err) => {
                        notify_error(format!("Cannot read {}: {err}", file.display()), window, cx)
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Dialog with a text area for `KEY=VALUE` lines.
    fn paste_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = cx.new(|cx| {
            gpui_kit::component::input::TextareaState::new(window, cx)
                .placeholder("# paste KEY=VALUE lines\nexport NACOS_USER=nacos")
                .auto_grow(6, 12)
        });
        let editor = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, window, _| {
            let (editor, text_ok) = (editor.clone(), text.clone());
            center_dialog(
                dialog
                    .title("Import variables from text")
                    .width(px(520.))
                    .child(gpui_kit::component::input::Textarea::new(&text).w_full())
                    .footer(
                        DialogFooter::new()
                            .gap_2()
                            .child(
                                Button::new("env-paste-cancel")
                                    .cursor_pointer()
                                    .outline()
                                    .label("Cancel")
                                    .on_click(|_, window, cx| window.close_dialog(cx)),
                            )
                            .child(
                                Button::new("env-paste-import")
                                    .cursor_pointer()
                                    .primary()
                                    .label("Import")
                                    .on_click(move |_, window, cx| {
                                        let body = text_ok.read(cx).value().to_string();
                                        window.close_dialog(cx);
                                        _ = editor.update(cx, |this, cx| {
                                            this.import_text(&body, window, cx)
                                        });
                                    }),
                            ),
                    ),
                window,
            )
        });
    }
}

impl Render for EnvEditor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let danger = cx.theme().danger;
        let error = self.error(cx);
        let id = self.id.clone();
        let rows = self.rows.iter().enumerate().map(|(index, row)| {
            let uid = row.uid;
            let (enabled, secret) = (row.enabled, row.secret);
            let rid = |part: &str| SharedString::from(format!("{id}-{uid}-{part}"));
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    Checkbox::new(rid("on"))
                        .small()
                        .checked(enabled)
                        .tooltip("Enabled")
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                            if let Some(row) = this.rows.get_mut(index) {
                                row.enabled = *checked;
                            }
                            cx.notify();
                        })),
                )
                .child(Input::new(&row.key).w(px(190.)).small())
                .child(
                    div().flex_1().min_w_0().child(
                        Input::new(&row.value)
                            .w_full()
                            .small()
                            .when(secret, |i| i.mask_toggle()),
                    ),
                )
                .child(
                    Button::new(rid("secret"))
                        .ghost()
                        .cursor_pointer()
                        .xsmall()
                        .icon(if secret {
                            LucideIcon::Lock
                        } else {
                            LucideIcon::LockOpen
                        })
                        .tooltip(if secret {
                            "Secret (masked) — click to show as plain text"
                        } else {
                            "Mark as secret"
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(row) = this.rows.get_mut(index) {
                                row.secret = !row.secret;
                                let masked = row.secret;
                                row.value
                                    .update(cx, |state, cx| state.set_masked(masked, window, cx));
                            }
                            cx.notify();
                        })),
                )
                .child(
                    Button::new(rid("delete"))
                        .ghost()
                        .cursor_pointer()
                        .xsmall()
                        .icon(LucideIcon::Trash)
                        .tooltip("Delete")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            window.dismiss_tooltip(cx);
                            if index < this.rows.len() {
                                this.rows.remove(index);
                            }
                            cx.notify();
                        })),
                )
        });
        let id_b = |part: &str| SharedString::from(format!("{id}-{part}"));
        v_flex()
            .gap_2()
            .w_full()
            .child(
                v_flex()
                    .id(id_b("rows"))
                    .gap_1()
                    .max_h(px(220.))
                    .overflow_y_scroll()
                    .children(rows)
                    .when(self.rows.is_empty(), |col| {
                        col.child(div().text_color(muted).child("No variables yet."))
                    }),
            )
            .when_some(error, |col, error| {
                col.child(div().text_color(danger).child(error))
            })
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        Button::new(id_b("add"))
                            .cursor_pointer()
                            .outline()
                            .small()
                            .icon(Icon::new(LucideIcon::Plus))
                            .label("Add")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.push_row(&EnvVar::new("", ""), window, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(id_b("import-file"))
                            .cursor_pointer()
                            .outline()
                            .small()
                            .label("Import file…")
                            .tooltip("Read a .env / KEY=VALUE file")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.pick_file(window, cx)),
                            ),
                    )
                    .child(
                        Button::new(id_b("import-text"))
                            .cursor_pointer()
                            .outline()
                            .small()
                            .label("Paste…")
                            .tooltip("Import pasted KEY=VALUE text")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.paste_dialog(window, cx)),
                            ),
                    )
                    .child(
                        Button::new(id_b("reset"))
                            .cursor_pointer()
                            .outline()
                            .small()
                            .label("Load Nacos template")
                            .tooltip(
                                "Fills in placeholder values; replace them with your real ones",
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.set_all(&env_vars::nacos_template(), window, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .text_color(muted)
                    .child("Not saved until you press Save."),
            )
            .when_some(self.preview.as_ref(), |col, preview| {
                let global = preview
                    .app
                    .upgrade()
                    .map(|app| app.read(cx).config.java.env.clone())
                    .unwrap_or_default();
                col.child(effective_section(
                    &global,
                    &self.vars(cx),
                    preview.module.as_deref(),
                    cx,
                ))
            })
    }
}

impl IsengardApp {
    /// Variables a launch of `group` starts with: global, then the service's
    /// own on top.
    pub(super) fn effective_env(&self, group: &str) -> Vec<env_vars::Effective> {
        let own = self
            .java_service_options
            .get(group)
            .map_or(&[][..], |o| o.env.as_slice());
        env_vars::merge(
            &self.config.java.env,
            own,
            env_vars::host_case_insensitive(),
        )
    }

    /// Env of the running instances differs from what a start would use now.
    pub(super) fn env_restart_required(&self, group: &str) -> bool {
        let fold = env_vars::host_case_insensitive();
        self.java_started_env
            .get(group)
            .is_some_and(|&hash| hash != env_vars::fingerprint(&self.effective_env(group), fold))
    }

    /// Remember the env an instance of `group` starts with (see
    /// [`Self::env_restart_required`]) and warn about `${NAME}` placeholders in
    /// its `bootstrap*.yml` that nothing provides. The service still starts.
    pub(super) fn prepare_service_env(
        &mut self,
        group: &str,
        name: &str,
        module: Option<&Path>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<(String, String)> {
        let effective = self.effective_env(group);
        let fold = env_vars::host_case_insensitive();
        self.java_started_env
            .insert(group.to_string(), env_vars::fingerprint(&effective, fold));
        if let Some(module) = module {
            let missing = env_vars::missing_placeholders(module, &effective, fold, |n| {
                std::env::var_os(n).is_some()
            });
            let list = |provided: env_vars::Provided| -> Vec<String> {
                missing
                    .iter()
                    .filter(|m| m.provided == provided)
                    .map(|m| format!("{} ({})", m.name, m.file))
                    .collect()
            };
            let (nowhere, inherited) = (
                list(env_vars::Provided::Nowhere),
                list(env_vars::Provided::InheritedOnly),
            );
            if !nowhere.is_empty() {
                notify_warning(
                    format!(
                        "{name}: not set in the environment: {}. Add them under Run options → \
                         Environment variables, or the service may fail to resolve the placeholder.",
                        nowhere.join(", ")
                    ),
                    window,
                    cx,
                );
            }
            if !inherited.is_empty() {
                notify_warning(
                    format!(
                        "{name}: {} {} from Isengard's own environment, not from the \
                         service config. Add them under Run options → Environment variables so the \
                         setup does not depend on your shell.",
                        inherited.join(", "),
                        if inherited.len() == 1 {
                            "comes"
                        } else {
                            "come"
                        }
                    ),
                    window,
                    cx,
                );
            }
        }
        env_vars::to_pairs(&effective)
    }

    /// Services section → Global variables…
    pub(super) fn edit_global_env(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let vars = self.config.java.env.clone();
        let editor = cx.new(|cx| EnvEditor::new("global-env", &vars, window, cx));
        let app = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, window, _| {
            let (app_ok, editor_ok) = (app.clone(), editor.clone());
            center_dialog(
                dialog
                    .title("Global variables")
                    .width(px(760.))
                    .child(
                        v_flex()
                            .gap_2()
                            .w_full()
                            .child("For every service; a service's own list wins.")
                            .child(editor.clone()),
                    )
                    .footer(
                        DialogFooter::new()
                            .gap_2()
                            .child(
                                Button::new("global-env-cancel")
                                    .cursor_pointer()
                                    .outline()
                                    .label("Cancel")
                                    .on_click(|_, window, cx| window.close_dialog(cx)),
                            )
                            .child(
                                Button::new("global-env-save")
                                    .cursor_pointer()
                                    .primary()
                                    .label("Save")
                                    .on_click(move |_, window, cx| {
                                        if let Some(error) = editor_ok.read(cx).error(cx) {
                                            return notify_error(error, window, cx);
                                        }
                                        let vars = editor_ok.read(cx).vars(cx);
                                        window.close_dialog(cx);
                                        _ = app_ok
                                            .update(cx, |this, cx| this.save_global_env(vars, cx));
                                    }),
                            ),
                    ),
                window,
            )
        });
    }

    /// Takes effect on the next start of each service.
    pub(super) fn save_global_env(&mut self, vars: Vec<EnvVar>, cx: &mut Context<Self>) {
        self.config.java.env = vars;
        self.config.save();
        cx.notify();
    }
}

/// Where the editor's list fits: the global list it sits on top of and the
/// service module whose `bootstrap*.yml` says what is needed.
struct Preview {
    app: WeakEntity<IsengardApp>,
    module: Option<PathBuf>,
}

/// The effective environment of a service, as shown under its table:
/// the global list merged with `service` (the list being edited, not yet
/// saved), each row tagged with where the value comes from. Names the
/// service's `bootstrap*.yml` needs that only Isengard's own environment
/// provides are listed dimmed and tagged, and names nothing provides as "not
/// set" — so a leaked shell variable cannot hide a missing setting.
fn effective_section(
    global: &[EnvVar],
    service: &[EnvVar],
    module: Option<&Path>,
    cx: &App,
) -> Stateful<Div> {
    let (muted, danger) = (cx.theme().muted_foreground, cx.theme().danger);
    let fold = env_vars::host_case_insensitive();
    let merged = env_vars::merge(global, service, fold);
    let mut needed = module.map_or_else(Vec::new, |module| {
        env_vars::missing_placeholders(module, &merged, fold, |n| std::env::var_os(n).is_some())
    });
    let mut seen = std::collections::HashSet::new();
    needed.retain(|m| seen.insert(m.name.clone()));
    let row = |key: String, shown: String, label: String, dim: bool, tag: Hsla| {
        h_flex()
            .gap_3()
            .when(dim, |r| r.opacity(0.6))
            .child(div().w(px(200.)).flex_shrink_0().truncate().child(key))
            .child(div().flex_1().min_w_0().truncate().child(shown))
            .child(div().flex_shrink_0().text_color(tag).child(label))
    };
    let configured = merged.iter().map(|e| {
        let shown = if e.secret {
            "••••••••".to_string()
        } else {
            e.value.clone()
        };
        let label = if e.overrides_global {
            format!("{} (overrides global)", e.source.label())
        } else {
            e.source.label().to_string()
        };
        row(e.key.clone(), shown, label, false, muted)
    });
    let from_needs = needed.iter().map(|m| match m.provided {
        env_vars::Provided::InheritedOnly => row(
            m.name.clone(),
            "•••••••• (value hidden)".to_string(),
            env_vars::Source::Inherited.label().to_string(),
            true,
            muted,
        ),
        env_vars::Provided::Nowhere => row(
            m.name.clone(),
            String::new(),
            format!("not set (needed by {})", m.file),
            false,
            danger,
        ),
    });
    v_flex()
        .id("service-env-effective")
        .gap_1()
        .w_full()
        .child("Effective environment")
        .child(
            div()
                .text_color(muted)
                .child("Dimmed: needed by the service but only inherited, not configured."),
        )
        .children(configured)
        .children(from_needs)
        .when(merged.is_empty() && needed.is_empty(), |col| {
            col.child(div().text_color(muted).child("Nothing is set."))
        })
}
