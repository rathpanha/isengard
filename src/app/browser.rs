//! Browser tab: show / hide the in-app browser in the editor area, and the
//! vertical tab list that takes the sidebar's place while it is open.
use super::*;
use crate::browser::{BrowserView, SetBrowserSearchEngine};
use gpui_kit::component::Icon;
use gpui_kit::component::spinner::Spinner;

/// Pin or unpin a browser tab (the tab list's right-click menu).
#[derive(Action, Clone, PartialEq, Deserialize)]
#[action(namespace = isengard, no_json)]
pub struct PinBrowserTab {
    pub id: u32,
    pub pinned: bool,
}

/// Close a browser tab (the tab list's right-click menu).
#[derive(Action, Clone, PartialEq, Deserialize)]
#[action(namespace = isengard, no_json)]
pub struct CloseBrowserTab(pub u32);

fn tab_title(title: &str, url: &str) -> String {
    match (url, title) {
        // A blank page has no title of its own (CEF reports the URL).
        ("" | "about:blank", _) => "New tab".to_string(),
        (url, "") => url.to_string(),
        (_, title) => title.to_string(),
    }
}

/// The tab's icon: a spinner while loading, else the page's favicon, else a globe.
fn tab_icon(tab: &browser_proto::TabInfo, muted: Hsla) -> AnyElement {
    if tab.loading {
        Spinner::new().small().into_any_element()
    } else if !tab.favicon.is_empty() {
        img(PathBuf::from(&tab.favicon))
            .size_4()
            .flex_shrink_0()
            .into_any_element()
    } else {
        Icon::new(LucideIcon::Globe)
            .small()
            .text_color(muted)
            .into_any_element()
    }
}

impl IsengardApp {
    pub(super) fn on_show_browser(
        &mut self,
        _: &ShowBrowser,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workspace.is_empty() {
            return;
        }
        if self.browser_open {
            self.browser_open = false;
            self.focus_active_editor(window, cx);
            cx.notify();
            return;
        }
        let browser = match &self.browser {
            Some(browser) => browser.clone(),
            None => {
                let settings = self.config.browser.clone();
                let browser = cx.new(|cx| {
                    let mut view = BrowserView::new(window, cx);
                    view.set_search(&settings.search_engine, &settings.search_url, cx);
                    view
                });
                // Re-render this view when the page, title or frame changes.
                cx.observe(&browser, |_, _, cx| cx.notify()).detach();
                self.browser = Some(browser.clone());
                browser
            }
        };
        self.browser_open = true;
        // The tab list lives in the sidebar, so it has to be showing.
        self.sidebar_visible = true;
        browser.update(cx, |view, cx| {
            view.start(window, cx);
            if view.page().url.is_empty() {
                view.focus_address(window, cx);
            }
        });
        cx.notify();
    }

    /// `Ctrl+T` / `⌘T`: a new browser tab while the Browser is showing.
    pub(super) fn on_new_browser_tab(
        &mut self,
        _: &NewBrowserTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.browser_open {
            return;
        }
        if let Some(browser) = self.browser.clone() {
            browser.update(cx, |view, cx| view.new_tab(window, cx));
        }
    }

    pub(super) fn on_pin_browser_tab(
        &mut self,
        action: &PinBrowserTab,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(browser) = self.browser.clone() {
            browser.update(cx, |view, _| view.pin_tab(action.id, action.pinned));
        }
    }

    pub(super) fn on_close_browser_tab(
        &mut self,
        action: &CloseBrowserTab,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(browser) = self.browser.clone() {
            browser.update(cx, |view, _| view.close_tab(action.0));
        }
    }

    /// Remember the search engine (`config.json` `browser.search_engine`).
    pub(super) fn on_set_browser_search_engine(
        &mut self,
        action: &SetBrowserSearchEngine,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.config.browser.search_engine = action.0.clone();
        self.config.save();
        let settings = self.config.browser.clone();
        if let Some(browser) = self.browser.clone() {
            browser.update(cx, |view, cx| {
                view.set_search(&settings.search_engine, &settings.search_url, cx)
            });
        }
    }

    /// Vertical tab list: one row per tab, then New tab.
    pub(super) fn render_browser_tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(browser) = self.browser.clone() else {
            return div().into_any_element();
        };
        let (tabs, active) = {
            let view = browser.read(cx);
            (view.tabs().to_vec(), view.active_tab())
        };
        let muted = cx.theme().muted_foreground;
        let mut rows: Vec<AnyElement> = Vec::new();
        // Pinned tabs are only their icon, side by side above the rows.
        let mut tiles: Vec<AnyElement> = Vec::new();
        for tab in tabs.iter().filter(|t| t.pinned) {
            let id = tab.id;
            let select = browser.clone();
            tiles.push(
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "browser-tab-row-{id}"
                    ))))
                    .context_menu(move |menu, _, _| {
                        menu.menu(
                            "Unpin tab",
                            Box::new(PinBrowserTab { id, pinned: false }),
                        )
                        .menu("Close tab", Box::new(CloseBrowserTab(id)))
                    })
                    .child(
                        Button::new(SharedString::from(format!("browser-tab-{id}")))
                            .ghost()
                            .cursor_pointer()
                            .selected(id == active)
                            .tooltip(tab_title(&tab.title, &tab.url))
                            .child(tab_icon(tab, muted))
                            .on_click(move |_, _, cx| {
                                select.update(cx, |view, _| view.select_tab(id));
                            }),
                    )
                    .into_any_element(),
            );
        }
        if !tiles.is_empty() {
            rows.push(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap_1()
                    .children(tiles)
                    .into_any_element(),
            );
        }
        for tab in tabs.into_iter().filter(|t| !t.pinned) {
            let id = tab.id;
            let pinned = tab.pinned;
            let select = browser.clone();
            let trailing = browser.clone();
            rows.push(
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "browser-tab-row-{id}"
                    ))))
                    .w_full()
                    .context_menu(move |menu, _, _| {
                        menu.menu(
                            if pinned { "Unpin tab" } else { "Pin tab" },
                            Box::new(PinBrowserTab {
                                id,
                                pinned: !pinned,
                            }),
                        )
                        .menu("Close tab", Box::new(CloseBrowserTab(id)))
                    })
                    .child(
                        ListItem::new(ElementId::Name(SharedString::from(format!(
                            "browser-tab-{id}"
                        ))))
                        .w_full()
                        .selected(id == active)
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap_2()
                                .items_center()
                                // The label is the click target; the trailing button is
                                // a sibling so the two never fight over the click.
                                .child(
                                    h_flex()
                                        .id(ElementId::Name(SharedString::from(format!(
                                            "browser-tab-select-{id}"
                                        ))))
                                        .flex_1()
                                        .min_w_0()
                                        .gap_2()
                                        .items_center()
                                        .cursor_pointer()
                                        .on_click(move |_, _, cx| {
                                            select.update(cx, |view, _| view.select_tab(id));
                                        })
                                        .child(tab_icon(&tab, muted))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .child(tab_title(&tab.title, &tab.url)),
                                        ),
                                )
                                // Pinned tabs have no close button; it unpins instead.
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "browser-tab-close-{id}"
                                    )))
                                    .ghost()
                                    .cursor_pointer()
                                    .xsmall()
                                    .icon(if pinned {
                                        LucideIcon::PinOff
                                    } else {
                                        LucideIcon::Close
                                    })
                                    .tooltip(if pinned { "Unpin tab" } else { "Close tab" })
                                    .on_click(
                                        move |_, window, cx| {
                                            window.dismiss_tooltip(cx);
                                            trailing.update(cx, |view, _| {
                                                if pinned {
                                                    view.pin_tab(id, false)
                                                } else {
                                                    view.close_tab(id)
                                                }
                                            });
                                        },
                                    ),
                                ),
                        ),
                    )
                    .into_any_element(),
            );
        }
        let new_tab = browser.clone();
        let binding = if cfg!(target_os = "macos") {
            "cmd-t"
        } else {
            "ctrl-t"
        };
        rows.push(
            ListItem::new("browser-new-tab")
                .w_full()
                .cursor_pointer()
                .on_click(move |_, window, cx| {
                    new_tab.update(cx, |view, cx| view.new_tab(window, cx));
                })
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .items_center()
                        .child(Icon::new(LucideIcon::Plus).small().text_color(muted))
                        .child(div().flex_1().min_w_0().child("New tab"))
                        .child(super::welcome::shortcut_keys(binding)),
                )
                .into_any_element(),
        );
        div()
            .id("browser-tabs")
            .size_full()
            .overflow_y_scroll()
            .child(v_flex().w_full().p_1().gap_1().children(rows))
            .into_any_element()
    }
}
