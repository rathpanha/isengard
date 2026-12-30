//! Layout paint: title bar, sidebar, editor area, status bar, `Render`.
use super::lsp::lsp_aggregate_color;
use super::tab::{DiffKind, TabBody};
use super::*;
use gpui_kit::component::Icon;
use gpui_kit::component::highlighter::MAX_HIGHLIGHT_BYTES;

impl IsengardApp {
    pub(super) fn render_sidebar_chrome(&self, cx: &mut Context<Self>) -> AnyElement {
        let view = self.shown_sidebar_view(cx);
        h_flex()
            .id("sidebar-view-toggle")
            .w_full()
            .h(px(theme::PANEL_HEADER_ROW_H))
            .items_center()
            .justify_start()
            .gap_1()
            .px_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().sidebar)
            .child(
                Button::new("sidebar-files")
                    .ghost()
                    .cursor_pointer()
                    .small()
                    .icon(LucideIcon::FolderTree)
                    .tooltip("Explorer")
                    .selected(view == SidebarView::Files)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.on_show_file_tree(&ShowFileTree, window, cx);
                    })),
            )
            .child(
                Button::new("sidebar-git")
                    .ghost()
                    .cursor_pointer()
                    .small()
                    .icon(LucideIcon::GitBranch)
                    .tooltip("Source Control")
                    .selected(view == SidebarView::Git)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.on_show_git(&ShowGit, window, cx);
                    })),
            )
            .child(
                Button::new("sidebar-search")
                    .ghost()
                    .cursor_pointer()
                    .small()
                    .icon(LucideIcon::Search)
                    .tooltip("Search")
                    .selected(view == SidebarView::Search)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.on_find_in_files(&FindInFiles, window, cx);
                    })),
            )
            .child(
                Button::new("sidebar-ssh")
                    .ghost()
                    .cursor_pointer()
                    .small()
                    .icon(LucideIcon::Server)
                    .tooltip("SSH Hosts")
                    .selected(view == SidebarView::Ssh)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.on_show_ssh(&ShowSsh, window, cx);
                    })),
            )
            .child(
                Button::new("sidebar-docker")
                    .ghost()
                    .cursor_pointer()
                    .small()
                    .icon(LucideIcon::Container)
                    .tooltip("Docker")
                    .selected(view == SidebarView::Docker)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.on_show_docker(&ShowDocker, window, cx);
                    })),
            )
            .when(self.java_view_available(cx), |row| {
                row.child(self.java_view_button(view == SidebarView::Java, cx))
            })
            .into_any_element()
    }

    /// The saved view, except Java in a folder with nothing Java shows Explorer.
    /// Decided at paint: the service scan finishes after the folder opens.
    fn shown_sidebar_view(&self, cx: &App) -> SidebarView {
        match self.sidebar_view {
            SidebarView::Java if !self.java_view_available(cx) => SidebarView::Files,
            view => view,
        }
    }
    /// The strip above the window body. With the OS's own title bar (the normal
    /// case, see `open_main_window`) macOS needs nothing — its menus are in the
    /// system menu bar — and Windows / Linux get a slim menu row. When GPUI had
    /// to fall back to client-side decorations (a Wayland compositor without
    /// server-side ones, e.g. GNOME) Kit's `TitleBar` draws the caption buttons
    /// around the same menu; its top corners follow the rounded window frame.
    pub(super) fn render_title_bar(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let client = matches!(window.window_decorations(), Decorations::Client { .. });
        match title_bar_kind(client, cfg!(target_os = "macos")) {
            TitleBarKind::None => None,
            TitleBarKind::Drawn => Some(
                TitleBar::new()
                    .rounded_t(frame_radius(window, cx))
                    // Linux CSD close calls `remove_window()` unless we handle it here
                    // (`on_window_should_close` is not invoked for that button).
                    .on_close_window(cx.listener(|this, _, window, cx| {
                        if this.confirm_close(window, cx) {
                            this.quit(cx);
                        }
                    }))
                    .child(
                        h_flex()
                            .flex_1()
                            .items_center()
                            .child(h_flex().flex_1().child(self.app_menu_bar.clone())),
                    )
                    .into_any_element(),
            ),
            TitleBarKind::MenuRow => Some(
                h_flex()
                    .id("app-menu-row")
                    .w_full()
                    .h(px(theme::MENU_ROW_HEIGHT))
                    .flex_none()
                    .px_2()
                    .items_center()
                    .bg(cx.theme().title_bar)
                    .border_b_1()
                    .border_color(cx.theme().title_bar_border)
                    .child(self.app_menu_bar.clone())
                    .into_any_element(),
            ),
        }
    }

    pub(super) fn render_editor_area(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(active) = self.tabs.active() else {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(cx.theme().muted_foreground)
                .child("Select a file to start editing")
                .into_any_element();
        };

        let active_ix = self.tabs.active_index().unwrap_or_default();
        let tab_count = self.tabs.iter().count();
        // TabBar::children requires bare `Tab` (Into<Tab>), so ContextMenu cannot
        // wrap a tab there — compose Kit `Tab`s in divs for the right-click menu.
        // (Tab itself is not an Element, so ContextMenu cannot wrap it either.)
        let mut tab_els: Vec<AnyElement> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(ix, tab)| {
                let path = tab.path.clone();
                let path_menu = path.clone();
                let path_drop = path.clone();
                let id = SharedString::from(format!("close-tab-{}", tab.path.display()));
                let menu_id = SharedString::from(format!("tab-{}", tab.path.display()));
                let label = tab.label();
                let preview = tab.preview;
                let modified = tab.is_modified;
                let dirty_color = cx.theme().blue;
                let close_others_disabled = tab_count <= 1;
                let selected = ix == active_ix;
                let drag = EditorTabDrag {
                    path: path.clone(),
                    label: SharedString::from(label.clone()),
                };
                // Drag must live on `Tab` (the hit target). An outer wrapper's
                // on_drag never fires — Tab/ContextMenu children eat the mouse
                // (terminal tabs work because drag is on the same h_flex).
                div()
                    .id(ElementId::Name(menu_id))
                    .context_menu(move |menu, _, _| {
                        menu.menu("Close", Box::new(CloseTabAt(path_menu.clone())))
                            .menu_with_disabled(
                                "Close Others",
                                Box::new(CloseOtherTabs(path_menu.clone())),
                                close_others_disabled,
                            )
                            .menu("Close All", Box::new(CloseAllTabs))
                    })
                    .child(
                        Tab::new()
                            // Unique id — Kit defaults every standalone Tab to 0.
                            .element_id(ElementId::Name(SharedString::from(format!(
                                "editor-tab-{}",
                                path.display()
                            ))))
                            // Icon+label as children (not Tab::prefix): Kit's
                            // inner left pad insets the icon; prefix would sit
                            // outside that pad and leave a 12px gap before the name.
                            // `.large()` = 36px — matches `theme::PANEL_HEADER_ROW_H`.
                            .large()
                            .aria_label(label.clone())
                            .child(
                                // Same icon↔label gap as file-tree rows.
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(tree_icon(
                                        &path,
                                        false,
                                        false,
                                        false,
                                        cx.theme().is_dark(),
                                    ))
                                    .child(label),
                            )
                            .selected(selected)
                            .cursor_pointer()
                            .when(preview, |tab| tab.italic())
                            .on_drag(drag, |drag, _, _, cx| {
                                cx.new(|_| TabDragPreview::new(drag.label.clone()))
                            })
                            .drag_over::<EditorTabDrag>(|this, _, _, cx| {
                                // Kit Tab paints L+R borders; color alone would
                                // highlight both. Zero the right like dock tabs.
                                this.border_l_2()
                                    .border_r_0()
                                    .border_color(cx.theme().drag_border)
                            })
                            .on_drop(cx.listener(move |this, drag: &EditorTabDrag, window, cx| {
                                this.drop_editor_tab_before(&drag.path, &path_drop, window, cx);
                            }))
                            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                                // Double-click the tab pins a preview (VS Code).
                                if ev.click_count() >= 2 {
                                    this.pin_tab(ix, cx);
                                }
                                this.activate_tab(ix, window, cx);
                            }))
                            .suffix(
                                h_flex()
                                    .items_center()
                                    .gap_1()
                                    // Same 12px from the tab's right border as the label's left padding.
                                    .mr_2()
                                    .when(modified, |this| {
                                        this.child(
                                            // Round dirty mark (docs/design.md §1).
                                            div()
                                                .size(px(6.))
                                                .flex_shrink_0()
                                                .rounded_full()
                                                .bg(dirty_color),
                                        )
                                    })
                                    .child(
                                        Button::new(id)
                                            .ghost()
                                            .cursor_pointer()
                                            .xsmall()
                                            .icon(IconName::Close)
                                            .tooltip("Close")
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                cx.stop_propagation();
                                                this.request_close(&path, window, cx);
                                            })),
                                    ),
                            ),
                    )
                    .into_any_element()
            })
            .collect();
        // Empty trailing zone so a tab can be dropped past the last one.
        tab_els.push(
            div()
                .id("editor-tabs-end")
                .h_full()
                .flex_1()
                .min_w_16()
                .drag_over::<EditorTabDrag>(|this, _, _, cx| this.bg(cx.theme().drop_target))
                .on_drop(cx.listener(|this, drag: &EditorTabDrag, window, cx| {
                    this.drop_editor_tab_at_end(&drag.path, window, cx);
                }))
                .into_any_element(),
        );
        let tab_bar = h_flex()
            .id("editor-tabs")
            .w_full()
            .h(px(theme::PANEL_HEADER_ROW_H))
            .flex_shrink_0()
            .items_center()
            .overflow_x_scroll()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().tab_bar)
            .children(tab_els);

        let show_preview_toolbar = active.supports_rendered_preview();
        let rendered_preview = active.rendered_preview();
        let conflict_toolbar = match &active.body {
            TabBody::Diff {
                kind: DiffKind::Conflict { hunk_choices, .. },
                old,
                new,
                ..
            } => {
                let old_text = old.read(cx).text().to_string();
                let new_text = new.read(cx).text().to_string();
                let total = conflict_hunks_cached(&old_text, &new_text).len();
                let done = hunk_choices.iter().filter(|c| c.is_some()).count();
                let status = if total == 0 {
                    "No line changes — use whole file".to_owned()
                } else {
                    format!("{done}/{total} changes · Accept on each highlight")
                };
                Some(
                    h_flex()
                        .w_full()
                        .h(px(theme::PANEL_HEADER_ROW_H))
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .px_2()
                        .border_b_1()
                        .border_color(cx.theme().border)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(status),
                        )
                        .child(
                            Button::new("conflict-accept-current")
                                .outline()
                                .small()
                                .cursor_pointer()
                                .label("Accept Current")
                                .tooltip("Accept whole file (Current)")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.accept_conflict_from_active_tab(
                                        ConflictSide::Current,
                                        window,
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Button::new("conflict-accept-incoming")
                                .outline()
                                .small()
                                .cursor_pointer()
                                .label("Accept Incoming")
                                .tooltip("Accept whole file (Incoming)")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.accept_conflict_from_active_tab(
                                        ConflictSide::Incoming,
                                        window,
                                        cx,
                                    );
                                })),
                        ),
                )
            }
            _ => None,
        };
        let preview_toolbar = show_preview_toolbar.then(|| {
            let preview = rendered_preview;
            h_flex()
                .w_full()
                .h(px(theme::PANEL_HEADER_ROW_H))
                .items_center()
                .justify_end()
                .gap_2()
                .px_2()
                .border_b_1()
                .border_color(cx.theme().border)
                .child(
                    ButtonGroup::new("rendered-view-mode")
                        .outline()
                        .small()
                        .child(
                            Button::new("rendered-edit")
                                .label("Edit")
                                .cursor_pointer()
                                .selected(!preview),
                        )
                        .child(
                            Button::new("rendered-preview")
                                .label("Preview")
                                .cursor_pointer()
                                .selected(preview),
                        )
                        .on_click(cx.listener(move |this, selected: &Vec<usize>, window, cx| {
                            let want_preview = selected.contains(&1);
                            this.set_rendered_preview(want_preview, window, cx);
                        })),
                )
        });

        let content = if active.is_image() {
            let path = active.path.clone();
            let id = SharedString::from(format!("image-preview-{}", path.display()));
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p_4()
                .bg(cx.theme().sidebar)
                .child(
                    img(path)
                        .id(id)
                        .object_fit(ObjectFit::Contain)
                        .max_w_full()
                        .max_h_full(),
                )
                .into_any_element()
        } else if active.is_diff() {
            let (old, new, kind) = match &active.body {
                TabBody::Diff { old, new, kind, .. } => (old.clone(), new.clone(), kind.clone()),
                _ => unreachable!("is_diff"),
            };
            let old_text = old.read(cx).text().to_string();
            let new_text = new.read(cx).text().to_string();
            let view = diff_view(&old_text, &new_text);
            let (old_marks, new_marks) = (&view.old_marks, &view.new_marks);
            let muted = cx.theme().muted_foreground;
            let border = cx.theme().border;
            let del = cx.theme().danger;
            let add = cx.theme().success;
            let mono = cx.theme().mono_font_family.clone();
            let mono_size = cx.theme().mono_font_size;
            let (old_accepts, new_accepts) = match &kind {
                DiffKind::Conflict { hunk_choices, .. } => {
                    let hunks = conflict_hunks_cached(&old_text, &new_text);
                    (
                        Self::conflict_hunk_accept_overlays(
                            &old,
                            &hunks,
                            hunk_choices,
                            ConflictSide::Current,
                            cx,
                        ),
                        Self::conflict_hunk_accept_overlays(
                            &new,
                            &hunks,
                            hunk_choices,
                            ConflictSide::Incoming,
                            cx,
                        ),
                    )
                }
                DiffKind::Change { .. } => (Vec::new(), Vec::new()),
            };
            let only = kind.only_side();
            h_flex()
                .size_full()
                .min_w_0()
                .when(only != Some(HunkSide::New), |row| {
                    row.child(Self::render_diff_pane(
                        kind.left_title(),
                        &old,
                        old_marks,
                        del,
                        muted,
                        border,
                        mono.clone(),
                        mono_size,
                        only.is_none(),
                        old_accepts,
                    ))
                })
                .when(only != Some(HunkSide::Old), |row| {
                    row.child(Self::render_diff_pane(
                        kind.right_title(),
                        &new,
                        new_marks,
                        add,
                        muted,
                        border,
                        mono,
                        mono_size,
                        false,
                        new_accepts,
                    ))
                })
                .into_any_element()
        } else if rendered_preview {
            let language = active.language().expect("text tab");
            let text = active.editor_state().expect("text tab").read(cx).value();
            match language {
                Language::Svg => {
                    let id = SharedString::from(format!("svg-preview-{}", active.path.display()));
                    let image = {
                        use std::hash::{Hash as _, Hasher as _};
                        let mut hasher = std::collections::hash_map::DefaultHasher::new();
                        (&active.path, text.as_str()).hash(&mut hasher);
                        let key = hasher.finish();
                        let mut slot = self.svg_preview.borrow_mut();
                        match slot.as_ref() {
                            Some((seen, image)) if *seen == key => image.clone(),
                            _ => {
                                // One raster stays cached; the one for the previous
                                // text would otherwise live as long as the process.
                                if let Some((_, old)) = slot.take() {
                                    old.remove_asset(cx);
                                }
                                let image = Arc::new(Image::from_bytes(
                                    ImageFormat::Svg,
                                    text.as_bytes().to_vec(),
                                ));
                                *slot = Some((key, image.clone()));
                                image
                            }
                        }
                    };
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .p_4()
                        .bg(cx.theme().sidebar)
                        .child(
                            img(image)
                                .id(id)
                                .object_fit(ObjectFit::Contain)
                                .max_w_full()
                                .max_h_full(),
                        )
                        .into_any_element()
                }
                _ => {
                    // Markdown (and any future TextView-based preview).
                    let id = SharedString::from(format!("md-preview-{}", active.path.display()));
                    div()
                        .size_full()
                        .p_4()
                        .overflow_hidden()
                        .child(
                            TextView::markdown(id, text)
                                .scrollable(true)
                                .selectable(true)
                                .style(crate::theme::text_view_style(cx)),
                        )
                        .into_any_element()
                }
            }
        } else {
            let state = active.editor_state().expect("text tab");
            let bulb = self.code_action_bulb(state, &active.path, cx);
            // Read here, not in the menu closure: the editor builds its context
            // menu while its own state is being updated, and reading it then panics.
            let cursor_line = state.read(cx).cursor_position().line;
            let fix_line = self.quick_fixes.line();
            let fixes: Vec<lsp_types::CodeAction> = self
                .quick_fixes
                .items
                .iter()
                .map(|f| f.action.clone())
                .collect();
            let editor = Editor::new(state)
                // A library source jdtls handed us is for reading (the Editor
                // re-applies this flag on every paint, so setting it on the
                // state alone would not stick).
                .readonly(crate::lsp::is_library_source(&active.path))
                .bordered(false)
                .p_0()
                .h_full()
                .font_family(cx.theme().mono_font_family.clone())
                .text_size(cx.theme().mono_font_size)
                .context_menu(move |menu, _, _| {
                    // Fixes were fetched ahead for the cursor line.
                    let menu = if fix_line == Some(cursor_line) && !fixes.is_empty() {
                        quick_fix::append_quick_fixes(menu.separator(), &fixes)
                    } else {
                        menu
                    };
                    menu.separator()
                        .menu("Add Selection to Agent", Box::new(AddSelectionToAgent))
                });
            div()
                .size_full()
                .relative()
                .child(editor)
                .children(bulb)
                .into_any_element()
        };

        v_flex()
            .size_full()
            .child(tab_bar)
            .children(conflict_toolbar)
            .children(preview_toolbar)
            .child(div().flex_1().min_h_0().child(content))
            .into_any_element()
    }

    /// Lightbulb over the line number of the cursor line when the language server
    /// reports a problem there; click (or Alt+Enter) opens the quick-fix popup.
    fn code_action_bulb(
        &self,
        state: &Entity<EditorState>,
        path: &Path,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let editor = state.read(cx);
        let (cursor, line_height) = editor.cursor_layout()?;
        if !crate::lsp::has_diagnostic_on_line(path, editor.cursor_position().line) {
            return None;
        }
        let top = cursor.origin.y + editor.scroll_offset().y - editor.input_bounds().origin.y;
        let size = px(16.);
        let state = state.clone();
        Some(
            div()
                .absolute()
                .left(px(2.))
                .top(top + (line_height - size) / 2.)
                .child(
                    Button::new("code-action-bulb")
                        .ghost()
                        .cursor_pointer()
                        .xsmall()
                        .icon(
                            Icon::new(LucideIcon::Lightbulb)
                                .size_3p5()
                                .text_color(cx.theme().danger),
                        )
                        .tooltip("Quick fixes (Alt+Enter)")
                        .on_click(move |_, window, cx| {
                            state.update(cx, |state, cx| state.focus(window, cx));
                            window.dispatch_action(Box::new(ShowQuickFixes), cx);
                        }),
                )
                .into_any_element(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_diff_pane(
        title: &'static str,
        state: &Entity<EditorState>,
        marks: &[OverviewMark],
        mark_color: Hsla,
        muted: Hsla,
        border: Hsla,
        mono: SharedString,
        mono_size: Pixels,
        with_right_border: bool,
        hunk_accepts: Vec<AnyElement>,
    ) -> AnyElement {
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .when(with_right_border, |el| el.border_r_1().border_color(border))
            .child(
                div()
                    .w_full()
                    .px_2()
                    .py_1()
                    .border_b_1()
                    .border_color(border)
                    .text_xs()
                    .text_color(muted)
                    .child(title),
            )
            .child(
                // Overview + hunk Accept chips are absolute overlays — a flex
                // sibling with `relative()` mark heights blew out pane layout.
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .relative()
                    .overflow_hidden()
                    .child(
                        Editor::new(state)
                            .readonly(true)
                            .bordered(false)
                            .p_0()
                            .h_full()
                            .font_family(mono)
                            .text_size(mono_size),
                    )
                    .child(Self::render_diff_overview(marks, mark_color, border))
                    .children(hunk_accepts),
            )
            .into_any_element()
    }

    /// Accept chips at the text column of each unresolved hunk (viewport + scroll).
    ///
    /// Conflict editors use `line_number(false)` + `folding(false)`. Kit still
    /// reserves `LINE_NUMBER_RIGHT_MARGIN` (6px) for code editors, and the
    /// Editor paints a Medium code-editor left pad of `min(input_px, 6)` = 6px.
    /// Overlay is a sibling of the whole Editor, so text column 0 is at 12px.
    /// `ponytail:` hardcoded Kit constants — upgrade if gutter width goes public.
    pub(super) fn conflict_hunk_accept_overlays(
        state: &Entity<EditorState>,
        hunks: &[ConflictHunk],
        choices: &[Option<ConflictSide>],
        side: ConflictSide,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        // Must match gpui-base `LINE_NUMBER_RIGHT_MARGIN` + Kit code-editor pad.
        const TEXT_LEFT: f32 = 6. + 6.;
        let state_read = state.read(cx);
        let line_h = state_read
            .line_height()
            .unwrap_or_else(|| cx.theme().mono_font_size * 1.4);
        let scroll_y = state_read.scroll_offset().y;
        let visible = state_read.visible_row_range();
        let side_label = side.label();
        let id_prefix = match side {
            ConflictSide::Current => "hunk-accept-current",
            ConflictSide::Incoming => "hunk-accept-incoming",
        };

        hunks
            .iter()
            .enumerate()
            .filter(|(i, _)| choices.get(*i).copied().flatten().is_none())
            .filter_map(|(i, hunk)| {
                let line = match side {
                    ConflictSide::Current => hunk.old_lines.start,
                    ConflictSide::Incoming => hunk.new_lines.start,
                };
                if let Some(vis) = &visible
                    && (line + 1 < vis.start || line > vis.end)
                {
                    return None;
                }
                let top = line_h * line as f32 + scroll_y;
                if top + line_h < px(0.) {
                    return None;
                }
                let tooltip = format!("Accept {side_label} for this change");
                Some(
                    div()
                        .id(ElementId::Name(SharedString::from(format!(
                            "{id_prefix}-{i}"
                        ))))
                        .absolute()
                        .top(top)
                        .left(px(TEXT_LEFT))
                        .child(
                            Button::new(SharedString::from(format!("{id_prefix}-btn-{i}")))
                                .outline()
                                .xsmall()
                                .cursor_pointer()
                                .label("Accept")
                                .tooltip(tooltip)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.accept_conflict_hunk(i, side, window, cx);
                                })),
                        )
                        .into_any_element(),
                )
            })
            .collect()
    }

    /// Overview ticks overlaid on the Kit scrollbar track (no marker API).
    ///
    /// Width = Kit `scrollbar::WIDTH` (16px). Marks pin `top` + `bottom` as
    /// document fractions — `.h(relative(…))` on absolute children stretches
    /// to the pane bottom (full-height bug on both conflict and change diffs).
    /// No track fill: only the ticks, so a whole-file add doesn't paint a
    /// solid full-height bar.
    pub(super) fn render_diff_overview(
        marks: &[OverviewMark],
        color: Hsla,
        _border: Hsla,
    ) -> AnyElement {
        // Same width as Kit's scrollbar track (`scrollbar::WIDTH` = 16px).
        // Marks fill that width edge-to-edge (no inset) so the tick matches
        // the scrollbar bar the user sees.
        const OVERVIEW_W: f32 = 16.;
        div()
            .id("diff-overview")
            .absolute()
            .top_0()
            .right_0()
            .bottom_0()
            .w(px(OVERVIEW_W))
            .overflow_hidden()
            .children(marks.iter().enumerate().map(|(i, mark)| {
                let bottom = (1.0 - mark.top - mark.height).clamp(0.0, 1.0);
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "diff-mark-{i}"
                    ))))
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(relative(mark.top))
                    .bottom(relative(bottom))
                    .bg(color.opacity(0.85))
            }))
            .into_any_element()
    }

    pub(super) fn render_status_bar(&self, radius: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let term_visible = self.terminal.read(cx).is_visible();
        let has_folders = self.file_tree.is_open();
        let sidebar_visible = self.sidebar_visible;
        let java_status = self.java_server_status(cx);
        let lsp_work = self.lsp_work_status();

        let left = h_flex()
            .gap_2()
            .items_center()
            .when(has_folders, |this| {
                this.child(
                    Button::new("toggle-sidebar")
                        .ghost()
                        .cursor_pointer()
                        .small()
                        .icon(if sidebar_visible {
                            Icon::new(IconName::PanelLeftClose).text_color(cx.theme().info)
                        } else {
                            Icon::new(IconName::PanelLeftOpen)
                        })
                        .tooltip_with_action(
                            if sidebar_visible {
                                "Hide Sidebar"
                            } else {
                                "Show Sidebar"
                            },
                            &ToggleSidebar,
                            None,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.on_toggle_sidebar(&ToggleSidebar, window, cx)
                        })),
                )
            })
            .child(self.screenshot_button(cx))
            .when_some(java_status, |this, status| this.child(status))
            .when_some(lsp_work, |this, status| this.child(status));

        let focus_lang = self.tabs.active().and_then(|t| t.language());
        let lsp_catalog = self.lsp.catalog_servers(focus_lang);
        // Always offer the icon while a folder is open (empty → short hint).
        let show_lsp = has_folders;

        let right = h_flex()
            .gap_4()
            .items_center()
            .when_some(self.tabs.active(), |this, tab| {
                if let Some(state) = tab.editor_state() {
                    let cursor = state.read(cx).cursor_position();
                    this.child(format!(
                        "Ln {}, Col {}",
                        cursor.line + 1,
                        cursor.character + 1
                    ))
                    .when_some(tab.indent(), |this, indent| {
                        this.child(self.indent_button(tab.path.clone(), indent, cx))
                    })
                    .when(document::is_large(state.read(cx).text().len()), |this| {
                        this.child(div().text_color(cx.theme().muted_foreground).child(
                            if state.read(cx).text().len() > MAX_HIGHLIGHT_BYTES {
                                "Large file: highlighting and language features off"
                            } else {
                                "Large file: language features off"
                            },
                        ))
                    })
                    .child(tab.language().unwrap().display_name())
                } else {
                    this.child("Image")
                }
            })
            .when(has_folders && self.java_context(), |this| {
                let active = self.active_jdk().cloned();
                let jdks = self.jdks.clone();
                let app = cx.entity().downgrade();
                this.child(
                    Popover::new("jdk-picker")
                        .anchor(Anchor::BottomRight)
                        .open(self.jdk_picker_open)
                        .on_open_change(cx.listener(|this, open, window, cx| {
                            this.jdk_picker_open = *open;
                            if !*open {
                                this.focus_active_editor(window, cx);
                            }
                            cx.notify();
                        }))
                        .trigger(
                            Button::new("status-jdk")
                                .ghost()
                                .cursor_pointer()
                                .xsmall()
                                .label(
                                    active
                                        .as_ref()
                                        .map_or("No JDK".to_string(), |j| j.short_label()),
                                )
                                .tooltip("Project JDK"),
                        )
                        .content(move |_state: &mut PopoverState, _, cx| {
                            let popover = cx.weak_entity();
                            let close = {
                                let app = app.clone();
                                move |popover: &WeakEntity<PopoverState>,
                                      window: &mut Window,
                                      cx: &mut App| {
                                    if let Some(p) = popover.upgrade() {
                                        p.update(cx, |p, cx| p.dismiss(window, cx));
                                    }
                                    _ = app.update(cx, |this, cx| {
                                        this.jdk_picker_open = false;
                                        cx.notify();
                                    });
                                }
                            };
                            v_flex()
                                .w(px(300.))
                                .max_h(px(320.))
                                .when(jdks.len() > 9, |col| col.h(px(320.)))
                                .gap_1()
                                .overflow_y_scrollbar()
                                .when(jdks.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .px_2()
                                            .py_1()
                                            .text_sm()
                                            .text_color(cx.theme().muted_foreground)
                                            .child("No JDK found. Install one, then Re-scan."),
                                    )
                                })
                                .children(jdks.iter().enumerate().map(|(i, jdk)| {
                                    let is_active =
                                        active.as_ref().is_some_and(|a| a.home == jdk.home);
                                    let home = jdk.home.clone();
                                    let (app, popover, close) =
                                        (app.clone(), popover.clone(), close.clone());
                                    Button::new(SharedString::from(format!("jdk-pick-{i}")))
                                        .ghost()
                                        .cursor_pointer()
                                        .small()
                                        .w_full()
                                        .justify_start()
                                        .when(is_active, |b| b.icon(LucideIcon::Check))
                                        .label(format!("{} · {}", jdk.short_label(), jdk.label()))
                                        .tooltip(jdk.home.display().to_string())
                                        .on_click(move |_, window, cx| {
                                            _ = app.update(cx, |this, cx| {
                                                this.select_jdk(home.clone(), window, cx)
                                            });
                                            close(&popover, window, cx);
                                        })
                                }))
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .child({
                                            let (app, popover, close) =
                                                (app.clone(), popover.clone(), close.clone());
                                            Button::new("jdk-add")
                                                .ghost()
                                                .cursor_pointer()
                                                .small()
                                                .icon(LucideIcon::Plus)
                                                .label("Add JDK…")
                                                .on_click(move |_, window, cx| {
                                                    close(&popover, window, cx);
                                                    _ = app.update(cx, |this, cx| {
                                                        this.add_jdk(window, cx)
                                                    });
                                                })
                                        })
                                        .child({
                                            let (app, popover, close) =
                                                (app.clone(), popover.clone(), close.clone());
                                            Button::new("jdk-rescan")
                                                .ghost()
                                                .cursor_pointer()
                                                .small()
                                                .icon(LucideIcon::RefreshCw)
                                                .label("Re-scan")
                                                .on_click(move |_, window, cx| {
                                                    close(&popover, window, cx);
                                                    _ = app.update(cx, |this, cx| {
                                                        this.rescan_jdks(window, cx)
                                                    });
                                                })
                                        }),
                                )
                        }),
                )
            })
            .when(show_lsp, |this| {
                let agg = lsp_aggregate_color(&lsp_catalog, cx);
                let app = cx.entity().downgrade();
                let servers = lsp_catalog;
                this.child(
                    // Painted by hand (not Kit `Badge::dot`) so it matches the
                    // other status marks in size and position.
                    div()
                        .relative()
                        .child(
                            Popover::new("lsp-catalog")
                                .anchor(Anchor::BottomRight)
                                .open(self.lsp_catalog_open)
                                .on_open_change(cx.listener(|this, open, window, cx| {
                                    this.lsp_catalog_open = *open;
                                    if !*open {
                                        this.focus_active_editor(window, cx);
                                    }
                                    cx.notify();
                                }))
                                .trigger(
                                    Button::new("status-lsp")
                                        .ghost()
                                        .cursor_pointer()
                                        .small()
                                        .icon(LucideIcon::BrainCircuit)
                                        .tooltip("Language Servers"),
                                )
                                .content(move |_state: &mut PopoverState, _, cx| {
                                    let popover = cx.weak_entity();
                                    let empty = servers.is_empty();
                                    // Auto-height popover: a long list needs a definite
                                    // height or it grows instead of scrolling.
                                    v_flex()
                                        .w(px(280.))
                                        .max_h(px(280.))
                                        .when(servers.len() > 8, |col| col.h(px(280.)))
                                        .gap_1()
                                        .overflow_y_scrollbar()
                                        .when(empty, |col| {
                                            col.child(
                                                div()
                                                    .px_2()
                                                    .py_1()
                                                    .text_sm()
                                                    .text_color(cx.theme().muted_foreground)
                                                    .child(
                                                        "Open a supported file to install its \
                                                         language server.",
                                                    ),
                                            )
                                        })
                                        .children(servers.iter().map(|server| {
                                            let app_install = app.clone();
                                            let app_remove = app.clone();
                                            let popover_install = popover.clone();
                                            let popover_remove = popover.clone();
                                            let key = server.process_key.clone();
                                            let key_remove = key.clone();
                                            let label = match &server.detail {
                                                Some(detail) => {
                                                    format!("{} · {detail}", server.label)
                                                }
                                                None => server.label.clone(),
                                            };
                                            let status_color = match &server.status {
                                                ServerDisplayStatus::Running => cx.theme().success,
                                                ServerDisplayStatus::Starting => cx.theme().warning,
                                                ServerDisplayStatus::Error(_) => cx.theme().danger,
                                                ServerDisplayStatus::Idle => {
                                                    cx.theme().muted_foreground
                                                }
                                            };
                                            // Status mark only. Empty flex kids collapse
                                            // `size_*` into a hairline bar — pin both axes.
                                            // Install when we have a recipe and no app-local
                                            // copy (PATH alone must not hide re-install).
                                            let can_install =
                                                !server.installed && server.recipe.is_some();
                                            let can_remove = server.installed
                                                && is_app_local(&server.process_key);
                                            // A running or failed server can be started afresh.
                                            let can_restart = matches!(
                                                server.status,
                                                ServerDisplayStatus::Running
                                                    | ServerDisplayStatus::Error(_)
                                            );
                                            let app_restart = app.clone();
                                            let popover_restart = popover.clone();
                                            let key_restart = server.process_key.clone();
                                            h_flex()
                                                .w_full()
                                                .items_center()
                                                .gap_2()
                                                .px_1()
                                                .py_1()
                                                .child(
                                                    div()
                                                        .w(px(7.))
                                                        .h(px(7.))
                                                        .min_w(px(7.))
                                                        .min_h(px(7.))
                                                        .flex_shrink_0()
                                                        .rounded_full()
                                                        .bg(status_color),
                                                )
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .flex_1()
                                                        .text_sm()
                                                        .truncate()
                                                        .child(label),
                                                )
                                                .when(can_install, |row| {
                                                    row.child(
                                                        Button::new(SharedString::from(format!(
                                                            "lsp-install-{key}"
                                                        )))
                                                        .ghost()
                                                        .cursor_pointer()
                                                        .xsmall()
                                                        .icon(LucideIcon::Download)
                                                        .tooltip("Install")
                                                        .on_click(move |_, window, cx| {
                                                            if let Some(p) =
                                                                popover_install.upgrade()
                                                            {
                                                                p.update(cx, |p, cx| {
                                                                    p.dismiss(window, cx);
                                                                });
                                                            }
                                                            let _ = app_install.update(
                                                                cx,
                                                                |this, cx| {
                                                                    this.lsp_catalog_open = false;
                                                                    this.run_lsp_install_command(
                                                                        &key, window, cx,
                                                                    );
                                                                    this.focus_active_editor(
                                                                        window, cx,
                                                                    );
                                                                    cx.notify();
                                                                },
                                                            );
                                                        }),
                                                    )
                                                })
                                                .when(can_restart, |row| {
                                                    row.child(
                                                        Button::new(SharedString::from(format!(
                                                            "lsp-restart-{key_restart}"
                                                        )))
                                                        .ghost()
                                                        .cursor_pointer()
                                                        .xsmall()
                                                        .icon(LucideIcon::RotateCw)
                                                        .tooltip("Restart")
                                                        .on_click(move |_, window, cx| {
                                                            if let Some(p) =
                                                                popover_restart.upgrade()
                                                            {
                                                                p.update(cx, |p, cx| {
                                                                    p.dismiss(window, cx);
                                                                });
                                                            }
                                                            let _ = app_restart.update(
                                                                cx,
                                                                |this, cx| {
                                                                    this.lsp_catalog_open = false;
                                                                    this.restart_lsp_servers(
                                                                        window, cx,
                                                                    );
                                                                    cx.notify();
                                                                },
                                                            );
                                                        }),
                                                    )
                                                })
                                                .when(can_remove, |row| {
                                                    row.child(
                                                        Button::new(SharedString::from(format!(
                                                            "lsp-remove-{key_remove}"
                                                        )))
                                                        .ghost()
                                                        .cursor_pointer()
                                                        .xsmall()
                                                        .icon(LucideIcon::Trash)
                                                        .tooltip("Remove")
                                                        .on_click(move |_, window, cx| {
                                                            if let Some(p) =
                                                                popover_remove.upgrade()
                                                            {
                                                                p.update(cx, |p, cx| {
                                                                    p.dismiss(window, cx);
                                                                });
                                                            }
                                                            let _ = app_remove.update(
                                                                cx,
                                                                |this, cx| {
                                                                    this.lsp_catalog_open = false;
                                                                    this.offer_lsp_remove(
                                                                        &key_remove,
                                                                        window,
                                                                        cx,
                                                                    );
                                                                    cx.notify();
                                                                },
                                                            );
                                                        }),
                                                    )
                                                })
                                        }))
                                }),
                        )
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .right_0()
                                .size(px(6.))
                                .rounded_full()
                                .bg(agg),
                        ),
                )
            })
            .child(self.usage_status(cx))
            .child(
                Button::new("toggle-terminal")
                    .ghost()
                    .cursor_pointer()
                    .small()
                    .icon(if term_visible {
                        Icon::new(IconName::SquareTerminal).text_color(cx.theme().info)
                    } else {
                        Icon::new(IconName::SquareTerminal)
                    })
                    .tooltip_with_action(
                        if term_visible {
                            "Minimize Terminal"
                        } else {
                            "Show Terminal"
                        },
                        &ToggleTerminal,
                        None,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.on_toggle_terminal(&ToggleTerminal, window, cx)
                    })),
            )
            .child(
                Button::new("toggle-agent")
                    .ghost()
                    .cursor_pointer()
                    .small()
                    .icon(if self.agent_visible {
                        Icon::new(LucideIcon::Bot).text_color(cx.theme().info)
                    } else {
                        Icon::new(LucideIcon::Bot)
                    })
                    .tooltip_with_action(
                        if self.agent_visible {
                            "Hide Agent Panel"
                        } else {
                            "Show Agent Panel"
                        },
                        &ToggleAgentPanel,
                        None,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.on_toggle_agent_panel(&ToggleAgentPanel, window, cx)
                    })),
            );

        // Flat bar; its bottom corners follow the rounded window frame.
        StatusBar::new()
            .left(left)
            .right(right)
            .text_xs()
            .rounded_b(radius)
            .into_any_element()
    }

    /// Editor column, optionally stacked with the terminal under it (not under the tree).
    pub(super) fn render_editor_with_terminal(&self, cx: &mut Context<Self>) -> AnyElement {
        let editor = panel_card(self.render_editor_area(cx), cx).into_any_element();
        self.stack_with_terminal(editor, cx)
    }

    pub(super) fn stack_with_terminal(
        &self,
        top: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.terminal.read(cx).is_visible() {
            return top;
        }
        let height = px(self.terminal_height.max(100.));
        let app = cx.entity().downgrade();
        // Key by workspace so Kit's ResizableState doesn't leak sizes across folders.
        let split_id = self
            .workspace
            .session_key()
            .unwrap_or_else(|| "none".into());
        v_resizable(SharedString::from(format!("editor-term-split-{split_id}")))
            .on_resize(move |state, _, cx| {
                let _ = app.update(cx, |this, cx| {
                    this.remember_terminal_height(state, cx);
                });
            })
            .child(resizable_panel().child(top))
            .child(
                resizable_panel()
                    .size(height)
                    .child(panel_card(self.terminal.clone(), cx)),
            )
            .into_any_element()
    }

    fn show_agent_panel(&self) -> bool {
        self.agent_visible && self.agent.is_some() && !self.show_welcome()
    }

    /// Agent panel as the right child of `agent-split` (full height beside
    /// sidebar + editor + terminal).
    fn with_agent_panel(&self, main: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let width = px(self.agent_width.max(200.));
        let app = cx.entity().downgrade();
        let split_id = self
            .workspace
            .session_key()
            .unwrap_or_else(|| "none".into());
        h_resizable(SharedString::from(format!("agent-split-{split_id}")))
            .on_resize(move |state, _, cx| {
                let _ = app.update(cx, |this, cx| {
                    this.remember_agent_width(state, cx);
                });
            })
            .child(resizable_panel().child(main))
            .child(
                resizable_panel().size(width).child(panel_card(
                    div()
                        .size_full()
                        .min_w_0()
                        .overflow_hidden()
                        .when_some(self.agent.clone(), |d, agent| d.child(agent)),
                    cx,
                )),
            )
            .into_any_element()
    }
}

impl Render for IsengardApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_quick_fixes(window, cx);
        let client = matches!(window.window_decorations(), Decorations::Client { .. });
        let main = if self.show_welcome() {
            panel_card(welcome::render(self, cx), cx).into_any_element()
        } else if self.file_tree.is_open() && self.sidebar_visible {
            let chrome = self.render_sidebar_chrome(cx);
            let body = match self.shown_sidebar_view(cx) {
                SidebarView::Files => {
                    let app = cx.entity().downgrade();
                    let edit = self
                        .tree_edit
                        .as_ref()
                        .map(|edit| (&edit.target, &edit.input));
                    self.file_tree.render(
                        self.workspace.display_name().into(),
                        edit,
                        move |path, permanent, window, cx| {
                            _ = app.update(cx, |this, cx| {
                                this.open_file(&path, permanent, window, cx)
                            });
                        },
                        cx,
                    )
                }
                SidebarView::Search => self.search.clone().into_any_element(),
                SidebarView::Git => self.git.clone().into_any_element(),
                SidebarView::Ssh => self.render_ssh_hosts(cx),
                SidebarView::Docker => self.render_docker_panel(cx),
                SidebarView::Java => self.render_java_panel(cx),
            };
            let sidebar = v_flex().size_full().min_w_0().child(chrome).child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .child(body),
            );
            let width = px(self.sidebar_width.max(100.));
            let app = cx.entity().downgrade();
            let split_id = self
                .workspace
                .session_key()
                .unwrap_or_else(|| "none".into());
            h_resizable(SharedString::from(format!("main-split-{split_id}")))
                .on_resize(move |state, _, cx| {
                    let _ = app.update(cx, |this, cx| {
                        this.remember_sidebar_width(state, cx);
                    });
                })
                .child(resizable_panel().size(width).child(panel_card(sidebar, cx)))
                .child(resizable_panel().child(self.render_editor_with_terminal(cx)))
                .into_any_element()
        } else {
            self.render_editor_with_terminal(cx)
        };
        let main = if self.show_agent_panel() {
            self.with_agent_panel(main, cx)
        } else {
            main
        };

        let title_bar = self.render_title_bar(window, cx);
        let radius = frame_radius(window, cx);
        v_flex()
            .id("isengard")
            .key_context("Isengard")
            .track_focus(&self.focus_handle)
            .size_full()
            .when(!client, |d| d.bg(cx.theme().background))
            .text_color(cx.theme().foreground)
            .font_family(cx.theme().font_family.clone())
            .on_action(cx.listener(Self::on_new_file))
            .on_action(cx.listener(Self::on_new_workspace))
            .on_action(cx.listener(Self::on_open_folder))
            .on_action(cx.listener(Self::on_open_file))
            .on_action(cx.listener(Self::on_open_workspace))
            .on_action(cx.listener(Self::on_add_folder_to_workspace))
            .on_action(cx.listener(Self::on_save_workspace_as))
            .on_action(cx.listener(Self::on_remove_workspace_folder))
            .on_action(cx.listener(Self::on_rename_path))
            .on_action(cx.listener(Self::on_move_path))
            .on_action(cx.listener(Self::on_reorder_root))
            .on_action(cx.listener(Self::on_toggle_dir))
            .on_action(cx.listener(Self::on_toggle_mark))
            .on_action(cx.listener(Self::on_clear_marks))
            .on_action(cx.listener(Self::on_delete_path))
            .on_action(cx.listener(Self::on_reveal_path))
            .on_action(cx.listener(Self::on_new_file_in))
            .on_action(cx.listener(Self::on_new_folder_in))
            .on_action(cx.listener(Self::on_new_java_in))
            .on_action(cx.listener(Self::on_new_package_in))
            .on_action(cx.listener(Self::on_new_module_in))
            .on_action(cx.listener(Self::on_add_as_module))
            .on_action(cx.listener(Self::on_copy_qualified_name))
            .on_action(cx.listener(Self::on_copy_source_path))
            .on_action(cx.listener(Self::on_run_java_file))
            .on_action(cx.listener(Self::on_reload_java_project))
            .on_action(cx.listener(Self::on_rename_selected_tree_item))
            .on_action(cx.listener(Self::on_delete_selected_tree_item))
            .on_action(cx.listener(Self::on_cut_path))
            .on_action(cx.listener(Self::on_copy_path))
            .on_action(cx.listener(Self::on_paste_path))
            .on_action(cx.listener(Self::on_cut_selected_tree_item))
            .on_action(cx.listener(Self::on_copy_selected_tree_item))
            .on_action(cx.listener(Self::on_paste_into_tree_selection))
            .on_action(cx.listener(Self::on_close_workspace))
            .on_action(cx.listener(Self::on_save))
            .on_action(cx.listener(Self::on_save_as))
            .on_action(cx.listener(Self::on_save_all))
            .on_action(cx.listener(Self::on_close_tab))
            .on_action(cx.listener(Self::on_close_tab_at))
            .on_action(cx.listener(Self::on_close_other_tabs))
            .on_action(cx.listener(Self::on_close_all_tabs))
            .on_action(cx.listener(Self::on_next_tab))
            .on_action(cx.listener(Self::on_prev_tab))
            .on_action(cx.listener(Self::on_increase_font))
            .on_action(cx.listener(Self::on_decrease_font))
            .on_action(cx.listener(Self::on_reset_font))
            .on_action(cx.listener(Self::on_toggle_preview))
            .on_action(cx.listener(Self::on_toggle_sidebar))
            .on_action(cx.listener(Self::on_find_in_files))
            .on_action(cx.listener(Self::on_show_file_tree))
            .on_action(cx.listener(Self::on_show_git))
            .on_action(cx.listener(Self::on_toggle_terminal))
            .on_action(cx.listener(Self::on_new_terminal))
            .on_action(cx.listener(Self::on_choose_terminal_shell))
            .on_action(cx.listener(Self::on_terminal_tabs_changed))
            .on_action(cx.listener(Self::on_close_terminal_tab))
            .on_action(cx.listener(Self::on_toggle_agent_panel))
            .on_action(cx.listener(Self::on_new_agent_chat))
            .on_action(cx.listener(Self::on_add_selection_to_agent))
            .on_action(cx.listener(Self::on_show_quick_fixes))
            .on_action(cx.listener(Self::on_run_quick_fix))
            .on_action(cx.listener(Self::on_about))
            .on_action(cx.listener(Self::on_check_for_updates))
            .on_action(cx.listener(Self::on_quit))
            .children(title_bar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    // The cards carry half the gap each; this is the other half
                    // at the window edge and against the flat title / status bars.
                    .p(px(theme::PANEL_GAP / 2.))
                    // Same surface as the title / status bars, so the cards
                    // read as inset panels on a frame (client-side the rounded
                    // frame itself is that surface).
                    .when(!client, |d| d.bg(cx.theme().title_bar))
                    .child(main),
            )
            .when(!self.show_welcome(), |this| {
                this.child(self.render_status_bar(radius, cx))
            })
    }
}

/// What the app puts above the window body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TitleBarKind {
    /// Client-side decorations: Kit's `TitleBar` with caption buttons + menu.
    Drawn,
    /// The OS draws the title bar; the app adds only its menu row.
    MenuRow,
    /// The OS draws the title bar and the menus live in the system menu bar.
    None,
}

pub(super) fn title_bar_kind(client_decorated: bool, macos: bool) -> TitleBarKind {
    match (client_decorated, macos) {
        (true, _) => TitleBarKind::Drawn,
        (false, true) => TitleBarKind::None,
        (false, false) => TitleBarKind::MenuRow,
    }
}
