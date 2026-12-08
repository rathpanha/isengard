//! The Browser view: toolbar (back / forward / reload / address bar) over the
//! page image the shared host paints. Input is forwarded to the host.
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use browser_proto::{Button as Btn, Command, Event, TabInfo, mods};
use gpui_kit::assets::IconName as LucideIcon;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

use super::client::{self, Conn, Msg};
use super::url::normalize;
use crate::theme;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// Not connected yet (the tab was never opened).
    Idle,
    Connecting,
    Ready,
    Unavailable(String),
}

pub struct BrowserView {
    address: Entity<InputState>,
    focus: FocusHandle,
    status: Status,
    /// The active tab (default while there is none).
    state: TabInfo,
    tabs: Vec<TabInfo>,
    blocked: u64,
    frame: Option<Arc<RenderImage>>,
    conn: Option<Arc<Conn>>,
    /// Where the page is painted this frame (window coordinates).
    bounds: Rc<Cell<Bounds<Pixels>>>,
    /// Last page size this window told the host (so paint only sends changes).
    sent_size: Rc<Cell<(u32, u32)>>,
    _subscriptions: Vec<Subscription>,
}

impl BrowserView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let address =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search or enter address"));
        let sub = cx.subscribe_in(
            &address,
            window,
            |this, input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    let text = input.read(cx).value().to_string();
                    this.navigate(&text, window, cx);
                }
            },
        );
        Self {
            address,
            focus: cx.focus_handle(),
            status: Status::Idle,
            state: TabInfo::default(),
            tabs: Vec::new(),
            blocked: 0,
            frame: None,
            conn: None,
            bounds: Rc::new(Cell::new(Bounds::default())),
            sent_size: Rc::new(Cell::new((0, 0))),
            _subscriptions: vec![sub],
        }
    }

    #[cfg(test)]
    pub fn address_text(&self, cx: &App) -> String {
        self.address.read(cx).value().to_string()
    }

    pub fn page(&self) -> &TabInfo {
        &self.state
    }

    pub fn tabs(&self) -> &[TabInfo] {
        &self.tabs
    }

    pub fn active_tab(&self) -> u32 {
        self.state.id
    }

    pub fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.send(Command::NewTab { url: None });
        self.focus_address(window, cx);
    }

    pub fn select_tab(&mut self, id: u32) {
        self.send(Command::SelectTab { id });
    }

    pub fn close_tab(&mut self, id: u32) {
        self.send(Command::CloseTab { id });
    }

    pub fn focus_address(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.address.update(cx, |input, cx| input.focus(window, cx));
    }

    /// Connect to (starting if needed) the shared host. Once per view.
    /// Compiled out of unit tests so they never launch Chromium.
    pub fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.status != Status::Idle {
            return;
        }
        self.status = Status::Connecting;
        #[cfg(not(test))]
        {
            let (tx, rx) = flume::unbounded();
            client::connect(tx);
            cx.spawn_in(window, async move |this, cx| {
                while let Ok(first) = rx.recv_async().await {
                    // Page frames can arrive faster than we paint: keep the
                    // newest one and handle everything else in order.
                    let mut batch = vec![first];
                    while let Ok(more) = rx.try_recv() {
                        batch.push(more);
                    }
                    let newest = batch.iter().rposition(|m| matches!(m, Msg::Frame(_)));
                    let alive = this
                        .update_in(cx, |this, window, cx| {
                            for (ix, msg) in batch.into_iter().enumerate() {
                                if matches!(msg, Msg::Frame(_)) && Some(ix) != newest {
                                    continue;
                                }
                                this.handle(msg, window, cx);
                            }
                        })
                        .is_ok();
                    if !alive {
                        break;
                    }
                }
            })
            .detach();
        }
        #[cfg(test)]
        let _ = (window, client::connect as fn(_));
        cx.notify();
    }

    /// Apply one message from the host connection.
    pub fn handle(&mut self, msg: Msg, window: &mut Window, cx: &mut Context<Self>) {
        match msg {
            Msg::Connected(conn) => {
                self.status = Status::Ready;
                self.conn = Some(conn);
                self.claim_size();
            }
            Msg::Event(Event::Tabs { tabs, active }) => {
                let switched = active != self.state.id;
                let state = tabs
                    .iter()
                    .find(|t| t.id == active)
                    .cloned()
                    .unwrap_or_default();
                let url_changed = switched || state.url != self.state.url;
                self.tabs = tabs;
                self.state = state;
                let input = self.address.read(cx);
                // Don't overwrite what is being typed, but an empty bar (a
                // window that just joined) always shows the page's address,
                // and another tab always replaces it.
                let editing = !switched
                    && input.focus_handle(cx).is_focused(window)
                    && !input.value().is_empty();
                if url_changed && !editing {
                    // A blank page shows as an empty bar (placeholder).
                    let url = match self.state.url.as_str() {
                        "about:blank" => String::new(),
                        url => url.to_string(),
                    };
                    self.address
                        .update(cx, |input, cx| input.set_value(url, window, cx));
                }
            }
            Msg::Event(Event::Blocked { count }) => self.blocked = count,
            Msg::Event(Event::Frame { .. }) => {}
            Msg::Frame(image) => {
                if let Some(old) = self.frame.replace(image) {
                    let _ = window.drop_image(old);
                }
            }
            Msg::Unavailable(why) => self.status = Status::Unavailable(why),
            Msg::Disconnected => {
                self.conn = None;
                self.status = Status::Unavailable("The browser engine stopped".into());
            }
        }
        cx.notify();
    }

    fn send(&self, cmd: Command) {
        if let Some(conn) = &self.conn {
            conn.send(&cmd);
        }
    }

    pub fn navigate(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(url) = normalize(text) else { return };
        self.send(Command::Navigate { url });
        self.focus.focus(window, cx);
    }

    /// Tell the host this window's page size (the focused window owns it).
    fn claim_size(&self) {
        let b = self.bounds.get();
        let (w, h) = (
            f32::from(b.size.width) as u32,
            f32::from(b.size.height) as u32,
        );
        if w > 0 && h > 0 {
            self.sent_size.set((w, h));
            self.send(Command::Resize {
                width: w,
                height: h,
            });
        }
    }

    /// Frame and view sizes differ when another window owns the size; take
    /// it back as soon as this one is used.
    fn reclaim_if_needed(&self) {
        let b = self.bounds.get();
        let size_differs = self.frame.as_ref().is_some_and(|f| {
            let s = f.size(0);
            s.width.0 != f32::from(b.size.width) as i32
                || s.height.0 != f32::from(b.size.height) as i32
        });
        if size_differs {
            self.claim_size();
        }
    }

    /// Window position → page position.
    fn page_point(&self, p: Point<Pixels>) -> (i32, i32) {
        let b = self.bounds.get();
        (
            f32::from(p.x - b.origin.x) as i32,
            f32::from(p.y - b.origin.y) as i32,
        )
    }

    fn mouse_button(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.focus(window, cx);
        self.reclaim_if_needed();
        let (x, y) = self.page_point(event.position);
        let button = match event.button {
            MouseButton::Left => Btn::Left,
            MouseButton::Right => Btn::Right,
            _ => Btn::Middle,
        };
        self.send(Command::Focus { focused: true });
        self.send(Command::MouseButton {
            x,
            y,
            button,
            down: true,
            clicks: event.click_count as i32,
        });
    }

    fn mouse_release(&mut self, event: &MouseUpEvent) {
        let (x, y) = self.page_point(event.position);
        let button = match event.button {
            MouseButton::Left => Btn::Left,
            MouseButton::Right => Btn::Right,
            _ => Btn::Middle,
        };
        self.send(Command::MouseButton {
            x,
            y,
            button,
            down: false,
            clicks: event.click_count as i32,
        });
    }
}

/// Windows virtual-key code for a GPUI key name.
fn virtual_key(key: &str) -> Option<i32> {
    Some(match key {
        "backspace" => 8,
        "tab" => 9,
        "enter" => 13,
        "escape" => 27,
        "space" => 32,
        "pageup" => 33,
        "pagedown" => 34,
        "end" => 35,
        "home" => 36,
        "left" => 37,
        "up" => 38,
        "right" => 39,
        "down" => 40,
        "delete" => 46,
        k if k.len() == 1 => {
            let c = k.chars().next()?.to_ascii_uppercase();
            if c.is_ascii_alphanumeric() {
                c as i32
            } else {
                return None;
            }
        }
        k if k.starts_with('f') => {
            111 + k[1..]
                .parse::<i32>()
                .ok()
                .filter(|n| (1..=12).contains(n))?
        }
        _ => return None,
    })
}

fn key_mods(m: &Modifiers) -> u32 {
    (if m.shift { mods::SHIFT } else { 0 })
        | (if m.control || m.platform {
            mods::CTRL
        } else {
            0
        })
        | (if m.alt { mods::ALT } else { 0 })
}

impl Render for BrowserView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let view = cx.entity().downgrade();
        let ready = self.status == Status::Ready;
        let can_back = ready && self.state.can_back;
        let can_forward = ready && self.state.can_forward;

        let toolbar = h_flex()
            .id("browser-toolbar")
            .w_full()
            .h(px(theme::PANEL_HEADER_ROW_H))
            .flex_none()
            .items_center()
            .gap_1()
            .px_2()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.sidebar)
            .child(
                Button::new("browser-back")
                    .ghost()
                    .small()
                    .icon(LucideIcon::ArrowLeft)
                    .tooltip("Back")
                    .disabled(!can_back)
                    .when(can_back, |b| b.cursor_pointer())
                    .on_click(cx.listener(|this, _, _, _| this.send(Command::Back))),
            )
            .child(
                Button::new("browser-forward")
                    .ghost()
                    .small()
                    .icon(LucideIcon::ArrowRight)
                    .tooltip("Forward")
                    .disabled(!can_forward)
                    .when(can_forward, |b| b.cursor_pointer())
                    .on_click(cx.listener(|this, _, _, _| this.send(Command::Forward))),
            )
            .child(
                Button::new("browser-reload")
                    .ghost()
                    .small()
                    .icon(LucideIcon::RotateCw)
                    .tooltip("Reload")
                    .loading(ready && self.state.loading)
                    .disabled(!ready)
                    .when(ready, |b| b.cursor_pointer())
                    .on_click(cx.listener(|this, _, _, _| this.send(Command::Reload))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.address).id("browser-address").w_full()),
            )
            .when(self.blocked > 0, |bar| {
                bar.child(
                    Button::new("browser-blocked")
                        .ghost()
                        .small()
                        .icon(LucideIcon::ShieldCheck)
                        .label(self.blocked.to_string())
                        .tooltip("Ads and trackers blocked"),
                )
            });

        let body = match (&self.frame, &self.status) {
            (Some(frame), _) => {
                let bounds = self.bounds.clone();
                let conn = self.conn.clone();
                let sent = self.sent_size.clone();
                div()
                    .id("browser-page")
                    .key_context("BrowserPage")
                    .track_focus(&self.focus)
                    .size_full()
                    .relative()
                    .overflow_hidden()
                    .cursor_default()
                    .child(img(frame.clone()).size_full())
                    .child(
                        // Measures where the page sits; sends the size to the
                        // host when this is the active window and it changed.
                        canvas(
                            move |b, window, _| {
                                bounds.set(b);
                                let size = (
                                    f32::from(b.size.width) as u32,
                                    f32::from(b.size.height) as u32,
                                );
                                // The first size always goes out; later ones only
                                // from the active window (it owns the size).
                                if (window.is_window_active() || sent.get() == (0, 0))
                                    && size != sent.get()
                                    && size.0 > 0
                                    && size.1 > 0
                                    && let Some(conn) = &conn
                                {
                                    sent.set(size);
                                    conn.send(&Command::Resize {
                                        width: size.0,
                                        height: size.1,
                                    });
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                    )
                    .on_mouse_down_out({
                        let view = view.clone();
                        move |_, _, cx| {
                            let _ = view
                                .update(cx, |this, _| this.send(Command::Focus { focused: false }));
                        }
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, e, w, cx| this.mouse_button(e, w, cx)),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, e, w, cx| this.mouse_button(e, w, cx)),
                    )
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(|this, e, w, cx| this.mouse_button(e, w, cx)),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, e, _, _| this.mouse_release(e)),
                    )
                    .on_mouse_up(
                        MouseButton::Right,
                        cx.listener(|this, e, _, _| this.mouse_release(e)),
                    )
                    .on_mouse_up(
                        MouseButton::Middle,
                        cx.listener(|this, e, _, _| this.mouse_release(e)),
                    )
                    .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, _| {
                        let (x, y) = this.page_point(e.position);
                        this.send(Command::MouseMove { x, y });
                    }))
                    .on_scroll_wheel(cx.listener(|this, e: &ScrollWheelEvent, _, _| {
                        this.reclaim_if_needed();
                        let (x, y) = this.page_point(e.position);
                        let d = e.delta.pixel_delta(px(20.));
                        this.send(Command::Wheel {
                            x,
                            y,
                            dx: f32::from(d.x) as i32,
                            dy: f32::from(d.y) as i32,
                        });
                    }))
                    .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                        let ks = &e.keystroke;
                        let Some(code) = virtual_key(&ks.key) else {
                            return;
                        };
                        let typed = (!ks.modifiers.control && !ks.modifiers.platform)
                            .then(|| match ks.key.as_str() {
                                "enter" => Some("\r".to_string()),
                                "tab" | "backspace" | "escape" | "delete" => None,
                                _ => ks.key_char.clone(),
                            })
                            .flatten();
                        this.send(Command::Key {
                            code,
                            text: typed,
                            down: true,
                            mods: key_mods(&ks.modifiers),
                        });
                        cx.stop_propagation();
                    }))
                    .on_key_up(cx.listener(|this, e: &KeyUpEvent, _, cx| {
                        let ks = &e.keystroke;
                        if let Some(code) = virtual_key(&ks.key) {
                            this.send(Command::Key {
                                code,
                                text: None,
                                down: false,
                                mods: key_mods(&ks.modifiers),
                            });
                            cx.stop_propagation();
                        }
                    }))
                    .into_any_element()
            }
            (None, status) => {
                let text = match status {
                    Status::Unavailable(why) => why.clone(),
                    Status::Idle | Status::Connecting => "Starting the browser engine…".to_string(),
                    Status::Ready => "Enter an address above".to_string(),
                };
                div()
                    .id("browser-empty")
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(theme.muted_foreground)
                    .child(text)
                    .into_any_element()
            }
        };

        v_flex()
            .id("browser-view")
            .size_full()
            .min_w_0()
            .bg(theme.background)
            .child(toolbar)
            .child(div().flex_1().min_h_0().child(body))
    }
}
