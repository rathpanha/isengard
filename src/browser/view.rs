//! The Browser view: toolbar (back / forward / reload / address bar) over the
//! page image the shared host paints. Input is forwarded to the host.
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use browser_proto::{
    BlockedEntry, Button as Btn, Command, CursorKind, Event, MenuAction, MenuEntry, TabInfo, mods,
};
use gpui_kit::assets::IconName as LucideIcon;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex, h_resizable,
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenu},
    resizable::resizable_panel,
    popover::{Popover, PopoverState},
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use serde::Deserialize;

use super::client::{self, Conn, Msg};
use super::url::{self, ENGINES, normalize};
use crate::theme;
use crate::ui::components::{notify_error, notify_success};

/// A pick from the page's right-click menu (index into the entries the host sent).
#[derive(Action, Clone, PartialEq, Deserialize)]
#[action(namespace = isengard, no_json)]
pub struct BrowserMenuPick(pub usize);

/// Use this search engine (a built-in id or `custom`) from now on.
#[derive(Action, Clone, PartialEq, Deserialize)]
#[action(namespace = isengard, no_json)]
pub struct SetBrowserSearchEngine(pub String);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// Not connected yet (the tab was never opened).
    Idle,
    Connecting,
    Ready,
    Unavailable(String),
}

/// Width of the page in mobile view.
const MOBILE_WIDTH: f32 = 390.;

struct OpenMenu {
    entries: Vec<MenuEntry>,
    popup: Entity<PopupMenu>,
    _dismiss: Subscription,
}

pub struct BrowserView {
    address: Entity<InputState>,
    focus: FocusHandle,
    status: Status,
    /// The active tab (default while there is none).
    state: TabInfo,
    tabs: Vec<TabInfo>,
    blocked: u64,
    /// What the blocker stopped, per host (asked for while its popover is open).
    blocked_list: Vec<BlockedEntry>,
    blocked_open: bool,
    frame: Option<Arc<RenderImage>>,
    /// DevTools pane beside the page: open, its image, focus and where it is painted.
    devtools: bool,
    /// The pane's width, kept as the user drags the divider.
    tools_width: f32,
    /// Pages shown as a phone sees them.
    mobile: bool,
    tools_frame: Option<Arc<RenderImage>>,
    tools_focus: FocusHandle,
    tools_bounds: Rc<Cell<Bounds<Pixels>>>,
    tools_sent: Rc<Cell<(u32, u32)>>,
    conn: Option<Arc<Conn>>,
    /// Where the page is painted this frame (window coordinates).
    bounds: Rc<Cell<Bounds<Pixels>>>,
    /// Last page size this window told the host (so paint only sends changes).
    sent_size: Rc<Cell<(u32, u32)>>,
    /// The cursor the page asked for.
    cursor: CursorKind,
    /// Chosen search engine id and the custom URL template (see `url`).
    engine: String,
    custom_search: String,
    /// The page's right-click menu while it is open: what each entry does,
    /// the popup, where it opens, and the dismiss subscription.
    menu: Option<OpenMenu>,
    /// Where the last right-click landed (window coordinates).
    menu_at: Point<Pixels>,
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
            blocked_list: Vec::new(),
            blocked_open: false,
            frame: None,
            devtools: false,
            tools_width: 480.,
            mobile: false,
            tools_frame: None,
            tools_focus: cx.focus_handle(),
            tools_bounds: Rc::new(Cell::new(Bounds::default())),
            tools_sent: Rc::new(Cell::new((0, 0))),
            conn: None,
            bounds: Rc::new(Cell::new(Bounds::default())),
            sent_size: Rc::new(Cell::new((0, 0))),
            cursor: CursorKind::Arrow,
            engine: String::new(),
            custom_search: String::new(),
            menu: None,
            menu_at: Point::default(),
            _subscriptions: vec![sub],
        }
    }

    #[cfg(test)]
    pub fn address_text(&self, cx: &App) -> String {
        self.address.read(cx).value().to_string()
    }

    #[cfg(test)]
    pub fn mobile(&self) -> bool {
        self.mobile
    }

    #[cfg(test)]
    pub fn devtools_open(&self) -> bool {
        self.devtools
    }

    #[cfg(test)]
    pub fn menu_open(&self) -> bool {
        self.menu.is_some()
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

    pub fn pin_tab(&mut self, id: u32, pinned: bool) {
        self.send(Command::PinTab { id, pinned });
    }

    /// Search with this engine (an id from `url::ENGINES`, or `custom`).
    pub fn set_search(&mut self, engine: &str, custom: &str, cx: &mut Context<Self>) {
        self.engine = engine.to_string();
        self.custom_search = custom.to_string();
        cx.notify();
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
            Msg::Event(Event::Blocked { count }) => {
                self.blocked = count;
                if self.blocked_open {
                    self.send(Command::BlockedList);
                }
            }
            Msg::Event(Event::BlockedList { entries }) => self.blocked_list = entries,
            Msg::Event(Event::Cursor { kind }) => self.cursor = kind,
            Msg::Event(Event::ContextMenu { entries }) => self.open_menu(entries, window, cx),
            Msg::Event(Event::CopyImage { path }) => match std::fs::read(&path) {
                Ok(bytes) => {
                    let image = Image::from_bytes(ImageFormat::Png, bytes);
                    cx.write_to_clipboard(ClipboardItem::new_image(&image));
                    notify_success("Image copied", window, cx);
                }
                Err(e) => notify_error(format!("Could not copy the image: {e}"), window, cx),
            },
            Msg::Event(Event::Saved { path }) => {
                let name = std::path::Path::new(&path)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or(path);
                notify_success(format!("Saved {name}"), window, cx);
            }
            Msg::Event(Event::DevTools { open }) => {
                self.devtools = open;
                self.tools_sent.set((0, 0));
                if open {
                    self.tools_focus.focus(window, cx);
                } else {
                    if let Some(old) = self.tools_frame.take() {
                        let _ = window.drop_image(old);
                    }
                    self.focus.focus(window, cx);
                }
            }
            Msg::Event(Event::Mobile { on }) => self.mobile = on,
            Msg::Event(Event::Frame { .. } | Event::DevToolsFrame { .. }) => {}
            Msg::DevToolsFrame(image) => {
                if let Some(old) = self.tools_frame.replace(image) {
                    let _ = window.drop_image(old);
                }
            }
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
        let template = url::search_template(&self.engine, &self.custom_search);
        let Some(url) = normalize(text, &template) else {
            return;
        };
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
        if event.button == MouseButton::Right {
            self.menu_at = event.position;
        }
        self.send_tools(Command::Focus { focused: false });
        self.send(Command::Focus { focused: true });
        self.send(Command::MouseButton {
            x,
            y,
            button,
            down: true,
            clicks: event.click_count as i32,
        });
    }

    /// Show the page's right-click menu (entries come from the host).
    fn open_menu(&mut self, entries: Vec<MenuEntry>, window: &mut Window, cx: &mut Context<Self>) {
        if entries.is_empty() {
            return;
        }
        let focus = self.focus.clone();
        let shown = entries.clone();
        let popup = PopupMenu::build(window, cx, move |mut menu, _, _| {
            // Picks go to the page (inside this view), not to whatever has focus.
            menu = menu.action_context(focus.clone());
            for (ix, entry) in shown.iter().enumerate() {
                menu = match entry {
                    MenuEntry::Separator => menu.separator(),
                    MenuEntry::Item { label, enabled, .. } => menu.menu_with_disabled(
                        label.clone(),
                        Box::new(BrowserMenuPick(ix)),
                        !*enabled,
                    ),
                };
            }
            menu
        });
        let dismiss = cx.subscribe_in(&popup, window, |this, _, _: &DismissEvent, window, cx| {
            this.menu = None;
            this.focus.focus(window, cx);
            cx.notify();
        });
        self.menu = Some(OpenMenu {
            entries,
            popup,
            _dismiss: dismiss,
        });
        cx.notify();
    }

    pub(crate) fn run_menu(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.menu.take() else { return };
        let Some(MenuEntry::Item { action, .. }) = open.entries.get(ix).cloned() else {
            return;
        };
        match action {
            MenuAction::Back => self.send(Command::Back),
            MenuAction::Forward => self.send(Command::Forward),
            MenuAction::Reload => self.send(Command::Reload),
            MenuAction::OpenInNewTab { url } => self.send(Command::NewTab { url: Some(url) }),
            MenuAction::CopyText { text } => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            MenuAction::CopyImage { url } => self.send(Command::CopyImage { url }),
            MenuAction::SaveAs { url } => self.save_as(url, window, cx),
            MenuAction::Edit { op } => self.send(Command::Edit { op }),
            MenuAction::Inspect => self.send(Command::DevTools { open: true }),
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Ask where to put it, then have the host download it (with the page's
    /// session, so logged-in files work).
    fn save_as(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        let name = file_name_of(&url);
        let dir = dirs::download_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(std::env::temp_dir);
        let chosen = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(path))) = chosen.await {
                let _ = this.update(cx, |this, _| {
                    this.send(Command::Save {
                        url,
                        path: path.to_string_lossy().into_owned(),
                    });
                });
            }
        })
        .detach();
    }

    /// Input for the DevTools pane.
    fn send_tools(&self, cmd: Command) {
        self.send(Command::DevToolsInput { cmd: Box::new(cmd) });
    }

    fn tools_point(&self, p: Point<Pixels>) -> (i32, i32) {
        let b = self.tools_bounds.get();
        (
            f32::from(p.x - b.origin.x) as i32,
            f32::from(p.y - b.origin.y) as i32,
        )
    }

    fn tools_mouse(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.tools_focus.focus(window, cx);
        self.send(Command::Focus { focused: false });
        self.send_tools(Command::Focus { focused: true });
        let (x, y) = self.tools_point(event.position);
        self.send_tools(Command::MouseButton {
            x,
            y,
            button: button_of(event.button),
            down: true,
            clicks: event.click_count as i32,
        });
    }

    fn tools_release(&mut self, event: &MouseUpEvent) {
        let (x, y) = self.tools_point(event.position);
        self.send_tools(Command::MouseButton {
            x,
            y,
            button: button_of(event.button),
            down: false,
            clicks: event.click_count as i32,
        });
    }

    fn toggle_devtools(&self) {
        self.send(Command::DevTools {
            open: !self.devtools,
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

/// A host frame pinned to the top-left at its own size. While the host
/// catches up with a resize the old frame stays 1:1 (cropped, or with the
/// backdrop showing) instead of stretching, which looked like zooming. A
/// window that does not own the view size scales it to fit.
fn frame_image(frame: &Arc<RenderImage>, owns_size: bool) -> AnyElement {
    let image = img(frame.clone());
    if owns_size {
        let size = frame.size(0);
        image
            .absolute()
            .top_0()
            .left_0()
            .w(px(size.width.0 as f32))
            .h(px(size.height.0 as f32))
            .into_any_element()
    } else {
        image.size_full().into_any_element()
    }
}

fn button_of(button: MouseButton) -> Btn {
    match button {
        MouseButton::Left => Btn::Left,
        MouseButton::Right => Btn::Right,
        _ => Btn::Middle,
    }
}

/// F12 or Ctrl+Shift+I.
fn is_devtools_key(ks: &Keystroke) -> bool {
    ks.key == "f12" || (ks.modifiers.control && ks.modifiers.shift && ks.key == "i")
}

fn key_down_command(ks: &Keystroke) -> Option<Command> {
    let code = virtual_key(&ks.key)?;
    let typed = (!ks.modifiers.control && !ks.modifiers.platform)
        .then(|| match ks.key.as_str() {
            "enter" => Some("\r".to_string()),
            "tab" | "backspace" | "escape" | "delete" => None,
            _ => ks.key_char.clone(),
        })
        .flatten();
    Some(Command::Key {
        code,
        text: typed,
        down: true,
        mods: key_mods(&ks.modifiers),
    })
}

fn key_up_command(ks: &Keystroke) -> Option<Command> {
    Some(Command::Key {
        code: virtual_key(&ks.key)?,
        text: None,
        down: false,
        mods: key_mods(&ks.modifiers),
    })
}

/// A sensible file name for saving `url`.
fn file_name_of(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    match path.rsplit('/').next() {
        Some(name) if !name.is_empty() && !name.contains(':') => name.to_string(),
        _ => "download".to_string(),
    }
}

fn cursor_style(kind: CursorKind) -> CursorStyle {
    match kind {
        CursorKind::Arrow | CursorKind::Wait => CursorStyle::Arrow,
        CursorKind::Hand => CursorStyle::PointingHand,
        CursorKind::Text => CursorStyle::IBeam,
        CursorKind::Cross => CursorStyle::Crosshair,
        CursorKind::ResizeH => CursorStyle::ResizeLeftRight,
        CursorKind::ResizeV => CursorStyle::ResizeUpDown,
        CursorKind::ResizeNesw => CursorStyle::ResizeUpRightDownLeft,
        CursorKind::ResizeNwse => CursorStyle::ResizeUpLeftDownRight,
        CursorKind::Move | CursorKind::Grabbing => CursorStyle::ClosedHand,
        CursorKind::Grab => CursorStyle::OpenHand,
        CursorKind::NotAllowed => CursorStyle::OperationNotAllowed,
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let owns_size = window.is_window_active();
        let theme = cx.theme().clone();
        let engine_id = self.engine.clone();
        let custom = self.custom_search.clone();
        let engine_name = url::search_name(&engine_id, &custom);
        let view = cx.entity().downgrade();
        let ready = self.status == Status::Ready;
        let can_back = ready && self.state.can_back;
        let can_forward = ready && self.state.can_forward;

        let list = self.blocked_list.clone();
        let total = self.blocked;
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
                Button::new("browser-engine")
                    .ghost()
                    .small()
                    .cursor_pointer()
                    .icon(LucideIcon::Search)
                    .tooltip(format!("Search with {engine_name}"))
                    .dropdown_menu({
                        let chosen = if ENGINES.iter().any(|e| e.id == engine_id) {
                            engine_id.clone()
                        } else if engine_id == url::CUSTOM && custom.contains("%s") {
                            url::CUSTOM.to_string()
                        } else {
                            ENGINES[0].id.to_string()
                        };
                        move |mut menu, _, _| {
                            for e in ENGINES {
                                menu = menu.menu_with_check(
                                    e.name,
                                    e.id == chosen,
                                    Box::new(SetBrowserSearchEngine(e.id.to_string())),
                                );
                            }
                            if custom.contains("%s") {
                                menu = menu.menu_with_check(
                                    url::search_name(url::CUSTOM, &custom),
                                    chosen == url::CUSTOM,
                                    Box::new(SetBrowserSearchEngine(url::CUSTOM.to_string())),
                                );
                            }
                            menu
                        }
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.address).id("browser-address").w_full()),
            )
            .child(
                Button::new("browser-mobile")
                    .ghost()
                    .small()
                    .icon(LucideIcon::Smartphone)
                    .tooltip("Mobile view")
                    .selected(self.mobile)
                    .disabled(!ready)
                    .when(ready, |b| b.cursor_pointer())
                    .on_click(cx.listener(|this, _, _, _| {
                        this.send(Command::Mobile { on: !this.mobile });
                    })),
            )
            .child(
                Popover::new("browser-blocked-popover")
                    .anchor(Anchor::TopRight)
                    .on_open_change(cx.listener(|this, open, _, cx| {
                        this.blocked_open = *open;
                        if *open {
                            this.send(Command::BlockedList);
                        }
                        cx.notify();
                    }))
                    .trigger(
                        Button::new("browser-blocked")
                            .ghost()
                            .small()
                            .compact()
                            .px_1()
                            .cursor_pointer()
                            .icon(LucideIcon::ShieldCheck)
                            .label(total.to_string())
                            .tooltip("Ads and trackers blocked"),
                    )
                    .content(move |_: &mut PopoverState, _, cx| {
                        let muted = cx.theme().muted_foreground;
                        v_flex()
                            .w(px(320.))
                            .max_h(px(360.))
                            .gap_1()
                            .child(
                                div()
                                    .px_2()
                                    .text_sm()
                                    .text_color(muted)
                                    .child(format!("{total} blocked since the browser started")),
                            )
                            .child(
                                v_flex()
                                    .id("browser-blocked-list")
                                    .max_h(px(320.))
                                    .overflow_y_scroll()
                                    .children(list.iter().map(|e| {
                                        h_flex()
                                            .px_2()
                                            .py_0p5()
                                            .gap_2()
                                            .text_sm()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .child(e.host.clone()),
                                            )
                                            .child(
                                                div().text_color(muted).child(e.count.to_string()),
                                            )
                                    })),
                            )
                    }),
            );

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
                    .cursor(cursor_style(self.cursor))
                    .bg(theme.background)
                    .child(frame_image(frame, owns_size))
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
                        if is_devtools_key(&e.keystroke) {
                            this.toggle_devtools();
                            cx.stop_propagation();
                        } else if let Some(cmd) = key_down_command(&e.keystroke) {
                            this.send(cmd);
                            cx.stop_propagation();
                        }
                    }))
                    .on_key_up(cx.listener(|this, e: &KeyUpEvent, _, cx| {
                        if let Some(cmd) = key_up_command(&e.keystroke) {
                            this.send(cmd);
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

        // Mobile view: the page is phone-wide, centred on a muted backdrop.
        let page = if self.mobile {
            div()
                .w(px(MOBILE_WIDTH))
                .max_w_full()
                .h_full()
                .flex_none()
                .child(body)
                .into_any_element()
        } else {
            body
        };
        let page_area = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .when(self.mobile, |this| {
                this.flex().justify_center().bg(theme.sidebar)
            })
            .child(page);

        let tools = self.devtools.then(|| {
            let bounds = self.tools_bounds.clone();
            let sent = self.tools_sent.clone();
            let conn = self.conn.clone();
            let body = div()
                .id("browser-devtools")
                .key_context("BrowserPage")
                .track_focus(&self.tools_focus)
                .relative()
                .overflow_hidden()
                .flex_1()
                .min_h_0()
                .w_full()
                .bg(theme.background)
                .when_some(self.tools_frame.clone(), |this, frame| {
                    this.child(frame_image(&frame, owns_size))
                })
                .child(
                    canvas(
                        move |b, window, _| {
                            bounds.set(b);
                            let size = (
                                f32::from(b.size.width) as u32,
                                f32::from(b.size.height) as u32,
                            );
                            if (window.is_window_active() || sent.get() == (0, 0))
                                && size != sent.get()
                                && size.0 > 0
                                && size.1 > 0
                                && let Some(conn) = &conn
                            {
                                sent.set(size);
                                conn.send(&Command::DevToolsResize {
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
                        let _ = view.update(cx, |this, _| {
                            this.send_tools(Command::Focus { focused: false })
                        });
                    }
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, e, w, cx| this.tools_mouse(e, w, cx)),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, e, w, cx| this.tools_mouse(e, w, cx)),
                )
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(|this, e, w, cx| this.tools_mouse(e, w, cx)),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, e, _, _| this.tools_release(e)),
                )
                .on_mouse_up(
                    MouseButton::Right,
                    cx.listener(|this, e, _, _| this.tools_release(e)),
                )
                .on_mouse_up(
                    MouseButton::Middle,
                    cx.listener(|this, e, _, _| this.tools_release(e)),
                )
                .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, _| {
                    let (x, y) = this.tools_point(e.position);
                    this.send_tools(Command::MouseMove { x, y });
                }))
                .on_scroll_wheel(cx.listener(|this, e: &ScrollWheelEvent, _, _| {
                    let (x, y) = this.tools_point(e.position);
                    let d = e.delta.pixel_delta(px(20.));
                    this.send_tools(Command::Wheel {
                        x,
                        y,
                        dx: f32::from(d.x) as i32,
                        dy: f32::from(d.y) as i32,
                    });
                }))
                .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                    if is_devtools_key(&e.keystroke) {
                        this.toggle_devtools();
                        cx.stop_propagation();
                    } else if let Some(cmd) = key_down_command(&e.keystroke) {
                        this.send_tools(cmd);
                        cx.stop_propagation();
                    }
                }))
                .on_key_up(cx.listener(|this, e: &KeyUpEvent, _, cx| {
                    if let Some(cmd) = key_up_command(&e.keystroke) {
                        this.send_tools(cmd);
                        cx.stop_propagation();
                    }
                }));
            v_flex()
                .size_full()
                .min_w_0()
                .border_l_1()
                .border_color(theme.border)
                .child(
                    h_flex()
                        .w_full()
                        .h(px(theme::PANEL_HEADER_ROW_H))
                        .flex_none()
                        .items_center()
                        .justify_between()
                        .px_2()
                        .border_b_1()
                        .border_color(theme.border)
                        .bg(theme.sidebar)
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child("DevTools"),
                        )
                        .child(
                            Button::new("browser-devtools-close")
                                .ghost()
                                .xsmall()
                                .cursor_pointer()
                                .icon(LucideIcon::Close)
                                .tooltip("Close DevTools")
                                .on_click(cx.listener(|this, _, _, _| {
                                    this.send(Command::DevTools { open: false });
                                })),
                        ),
                )
                .child(body)
        });

        let menu = self.menu.as_ref().map(|open| open.popup.clone());
        let at = self.menu_at;
        v_flex()
            .id("browser-view")
            .size_full()
            .min_w_0()
            .bg(theme.background)
            .on_action(cx.listener(|this, pick: &BrowserMenuPick, window, cx| {
                this.run_menu(pick.0, window, cx);
            }))
            .when_some(menu, |this, popup| {
                this.child(deferred(
                    anchored()
                        .position(at)
                        .snap_to_window_with_margin(px(8.))
                        .child(popup),
                ))
            })
            .child(toolbar)
            .child(div().flex_1().min_h_0().w_full().child(match tools {
                Some(pane) => {
                    let view = view.clone();
                    h_resizable("browser-devtools-split")
                        .on_resize(move |state, _, cx| {
                            let width = state.read(cx).sizes().get(1).map(|w| f32::from(*w));
                            if let Some(w) = width {
                                let _ = view.update(cx, |this, _| {
                                    this.tools_width = w.clamp(280., 1200.);
                                });
                            }
                        })
                        .child(resizable_panel().child(page_area))
                        .child(
                            resizable_panel()
                                .size(px(self.tools_width))
                                .size_range(px(280.)..px(1200.))
                                .child(pane),
                        )
                        .into_any_element()
                }
                None => h_flex().size_full().child(page_area).into_any_element(),
            }))
    }
}
