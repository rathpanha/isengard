//! Browser tab: show / hide the in-app browser in the editor area, and the
//! vertical tab list that takes the sidebar's place while it is open.
use super::*;
use crate::browser::BrowserView;
use gpui_kit::component::Icon;
use gpui_kit::component::spinner::Spinner;

fn tab_title(title: &str, url: &str) -> String {
    match (url, title) {
        // A blank page has no title of its own (CEF reports the URL).
        ("" | "about:blank", _) => "New tab".to_string(),
        (url, "") => url.to_string(),
        (_, title) => title.to_string(),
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
                let browser = cx.new(|cx| BrowserView::new(window, cx));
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
        for tab in tabs {
            let id = tab.id;
            let select = browser.clone();
            let close = browser.clone();
            rows.push(
                ListItem::new(ElementId::Name(SharedString::from(format!("browser-tab-{id}"))))
                    .w_full()
                    .selected(id == active)
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_2()
                            .items_center()
                            // The label is the click target; the close button is a
                            // sibling so the two never fight over the click.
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
                                    .child(if tab.loading {
                                        Spinner::new().small().into_any_element()
                                    } else {
                                        Icon::new(LucideIcon::Globe)
                                            .small()
                                            .text_color(muted)
                                            .into_any_element()
                                    })
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .child(tab_title(&tab.title, &tab.url)),
                                    ),
                            )
                            .child(
                                Button::new(SharedString::from(format!("browser-tab-close-{id}")))
                                    .ghost()
                                    .cursor_pointer()
                                    .xsmall()
                                    .icon(IconName::Close)
                                    .tooltip("Close tab")
                                    .on_click(move |_, window, cx| {
                                        window.dismiss_tooltip(cx);
                                        close.update(cx, |view, _| view.close_tab(id));
                                    }),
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
