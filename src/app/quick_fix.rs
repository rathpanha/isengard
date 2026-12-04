//! Quick fixes / refactors from the language server as a context menu (`Alt+Enter`,
//! the lightbulb, and the editor's right-click menu), IntelliJ style.
//!
//! Right-click builds its menu synchronously, so the actions for a line that has a
//! reported problem are fetched ahead (`sync_quick_fixes`, from `render`) and cached;
//! `Alt+Enter` / the bulb always ask the server fresh and show the menu when it answers.

use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::component::input::{CodeActionProvider, RopeExt as _};
use gpui_kit::component::native_menu::NativeMenu;
use lsp_types::CodeAction;

use super::*;

/// What a cached action list was fetched for; a change means refetch.
type FixKey = (PathBuf, u32, usize, u64);

pub(super) struct QuickFix {
    pub action: CodeAction,
    provider: Rc<dyn CodeActionProvider>,
    state: Entity<EditorState>,
}

#[derive(Default)]
pub(super) struct QuickFixes {
    key: Option<FixKey>,
    pub items: Vec<QuickFix>,
}

/// Menu grouping, in display order.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Group {
    QuickFix,
    Refactor,
    Source,
    Other,
}

fn group_of(action: &CodeAction) -> Group {
    match action.kind.as_ref().map(|k| k.as_str()) {
        Some(k) if k.starts_with("quickfix") => Group::QuickFix,
        Some(k) if k.starts_with("refactor") => Group::Refactor,
        Some(k) if k.starts_with("source") => Group::Source,
        _ => Group::Other,
    }
}

/// Append one menu item per action, a separator between groups. Each item runs
/// `RunQuickFix(index into the cached list)`.
pub(super) fn append_quick_fixes(mut menu: NativeMenu, actions: &[CodeAction]) -> NativeMenu {
    let mut last = None;
    for (ix, action) in actions.iter().enumerate() {
        let group = group_of(action);
        if last.is_some_and(|l| l != group) {
            menu = menu.separator();
        }
        last = Some(group);
        let icon = match group {
            Group::QuickFix => LucideIcon::Lightbulb,
            Group::Refactor => LucideIcon::Wrench,
            Group::Source => LucideIcon::Code,
            Group::Other => LucideIcon::Sparkles,
        };
        menu = menu.menu_with_icon(action.title.clone(), icon, Box::new(RunQuickFix(ix)));
    }
    menu
}

impl QuickFixes {
    /// Cursor line the cached list belongs to.
    pub fn line(&self) -> Option<u32> {
        self.key.as_ref().map(|k| k.1)
    }
}

impl IsengardApp {
    /// The fix-list key for the cursor line of the active text editor.
    fn quick_fix_key(&self, cx: &App) -> Option<(Entity<EditorState>, FixKey)> {
        let tab = self.tabs.active()?;
        let state = tab.editor_state()?.clone();
        let editor = state.read(cx);
        let key = (
            tab.path.clone(),
            editor.cursor_position().line,
            editor.text().len(),
            crate::lsp::diagnostics_stamp(&tab.path),
        );
        Some((state, key))
    }

    /// Keep the cached list in step with the cursor line (called from `render`;
    /// a no-op unless the line, the text or the server's problems changed).
    pub(super) fn sync_quick_fixes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((state, key)) = self.quick_fix_key(cx) else {
            return;
        };
        if self.quick_fixes.key.as_ref() == Some(&key) {
            return;
        }
        self.quick_fixes.key = Some(key.clone());
        self.quick_fixes.items.clear();
        if !crate::lsp::has_diagnostic_on_line(&key.0, key.1) {
            return;
        }
        self.fetch_quick_fixes(&state, key, false, window, cx);
    }

    /// Ask the server for the actions at the cursor (the whole line when it has
    /// problems, so any of them applies) and cache them under `key`. With `show`,
    /// open the menu at the cursor when they arrive.
    fn fetch_quick_fixes(
        &mut self,
        state: &Entity<EditorState>,
        key: FixKey,
        show: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(provider) = state.read(cx).lsp().code_action_providers.first().cloned() else {
            if show {
                notify_warning("No language server for this file", window, cx);
            }
            return;
        };
        let range = {
            let editor = state.read(cx);
            let text = editor.text();
            if crate::lsp::has_diagnostic_on_line(&key.0, key.1)
                && editor.selected_range().is_empty()
            {
                text.line_start_offset(key.1 as usize)..text.line_end_offset(key.1 as usize)
            } else {
                editor.selected_range()
            }
        };
        let task = provider.code_actions(state.clone(), range, window, cx);
        let state = state.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| {
                // The cursor moved on while the server was thinking.
                if this.quick_fix_key(cx).map(|(_, k)| k).as_ref() != Some(&key) {
                    return;
                }
                let actions = match result {
                    Ok(actions) => actions,
                    Err(err) => {
                        log::warn!("code actions: {err:#}");
                        Vec::new()
                    }
                };
                this.quick_fixes.items = actions
                    .into_iter()
                    .map(|action| QuickFix {
                        action,
                        provider: provider.clone(),
                        state: state.clone(),
                    })
                    .collect();
                cx.notify();
                if show {
                    this.show_quick_fix_menu(&state, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn show_quick_fix_menu(
        &mut self,
        state: &Entity<EditorState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((cursor, line_height)) = state.read(cx).cursor_layout() else {
            return;
        };
        let actions: Vec<CodeAction> = self
            .quick_fixes
            .items
            .iter()
            .map(|f| f.action.clone())
            .collect();
        let menu = append_quick_fixes(NativeMenu::new(), &actions);
        let menu = if actions.is_empty() {
            menu
        } else {
            menu.separator()
        };
        menu.menu_with_icon(
            "Add to agent context",
            LucideIcon::Sparkles,
            Box::new(AddSelectionToAgent),
        )
        .show(
            cursor.origin + point(px(0.), line_height + px(2.)),
            window,
            cx,
        );
    }

    /// `Alt+Enter` / lightbulb.
    pub(super) fn on_show_quick_fixes(
        &mut self,
        _: &ShowQuickFixes,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((state, key)) = self.quick_fix_key(cx) else {
            return;
        };
        self.quick_fixes.key = Some(key.clone());
        self.fetch_quick_fixes(&state, key, true, window, cx);
    }

    pub(super) fn on_run_quick_fix(
        &mut self,
        action: &RunQuickFix,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(fix) = self.quick_fixes.items.get(action.0) else {
            return;
        };
        let task = fix.provider.perform_code_action(
            fix.state.clone(),
            fix.action.clone(),
            true,
            window,
            cx,
        );
        cx.spawn_in(window, async move |_, cx| {
            if let Err(err) = task.await {
                cx.update(|window, cx| notify_error(format!("{err:#}"), window, cx))
                    .ok();
            }
        })
        .detach();
    }
}
