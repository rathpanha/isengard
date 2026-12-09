//! `isengard-browser`: the one Chromium (CEF) process every Isengard window
//! shares. It renders off-screen into a memory-mapped frame file and talks to
//! the windows over a Unix socket (`browser-proto`). It exits when the last
//! window disconnects.
mod adblock;

use browser_proto::{
    BlockedEntry, Button, Command, CursorKind, EditOp, Event, MenuAction, MenuEntry, TabInfo, decode, encode, frame,
};
use cef::*;
use memmap2::MmapMut;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

const HOME_URL: &str = "about:blank";

/// What every window is told about the tabs.
#[derive(Default)]
struct Meta {
    tabs: Vec<TabInfo>,
    active: u32,
    next_id: u32,
}

struct Shared {
    /// `(window id, socket)`.
    clients: Mutex<Vec<(u64, UnixStream)>>,
    meta: Mutex<Meta>,
    last_frame: Mutex<Option<Event>>,
    frame: Mutex<MmapMut>,
    seq: AtomicU64,
    blocked: AtomicU64,
    width: AtomicU32,
    height: AtomicU32,
    /// The DevTools pane: its own frame file, size and latest frame.
    dt_frame: Mutex<MmapMut>,
    dt_seq: AtomicU64,
    dt_width: AtomicU32,
    dt_height: AtomicU32,
    dt_last: Mutex<Option<Event>>,
}

static SHARED: OnceLock<Shared> = OnceLock::new();

fn shared() -> &'static Shared {
    SHARED.get().expect("shared state is set before CEF starts")
}

/// Set once the host is shutting down: closing the last tab must not open another.
static CLOSING: AtomicBool = AtomicBool::new(false);

struct Tab {
    id: u32,
    browser: Browser,
}

thread_local! {
    /// The browsers live on CEF's UI thread; commands are posted there.
    static TABS: RefCell<Vec<Tab>> = const { RefCell::new(Vec::new()) };
}

thread_local! {
    /// The DevTools browser of the active tab, while open.
    static DEVTOOLS: RefCell<Option<Browser>> = const { RefCell::new(None) };
}

thread_local! {
    /// For each browser being created: should it start pinned?
    static PENDING_PINS: RefCell<VecDeque<bool>> = const { RefCell::new(VecDeque::new()) };
}

fn saved_pins() -> Vec<String> {
    std::fs::read_to_string(browser_proto::pinned_path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Remember the pinned tabs' addresses for the next start.
fn save_pins() {
    if CLOSING.load(Ordering::Relaxed) {
        return; // browsers closing at shutdown must not empty the list
    }
    let urls: Vec<String> = shared()
        .meta
        .lock()
        .unwrap()
        .tabs
        .iter()
        .filter(|t| t.pinned && !t.url.is_empty() && t.url != "about:blank")
        .map(|t| t.url.clone())
        .collect();
    if urls != saved_pins() {
        let _ = std::fs::write(
            browser_proto::pinned_path(),
            serde_json::to_string(&urls).unwrap_or_default(),
        );
    }
}

/// Pinned tabs come first; (un)pinning moves a tab to the edge of that block.
fn set_pinned(id: u32, pinned: bool) {
    {
        let mut m = shared().meta.lock().unwrap();
        let Some(ix) = m.tabs.iter().position(|t| t.id == id) else { return };
        let mut tab = m.tabs.remove(ix);
        tab.pinned = pinned;
        let at = m.tabs.iter().take_while(|t| t.pinned).count();
        m.tabs.insert(at, tab);
    }
    save_pins();
    broadcast_tabs();
}

/// Our tab id for a CEF browser.
fn tab_id(browser: &Browser) -> Option<u32> {
    let ident = browser.identifier();
    TABS.with(|t| {
        t.borrow()
            .iter()
            .find(|tab| tab.browser.identifier() == ident)
            .map(|tab| tab.id)
    })
}

fn active_id() -> u32 {
    shared().meta.lock().unwrap().active
}

fn broadcast_tabs() {
    let (tabs, active) = {
        let m = shared().meta.lock().unwrap();
        (m.tabs.clone(), m.active)
    };
    broadcast(&Event::Tabs { tabs, active });
}

/// Update one tab's facts and tell the windows.
fn update_tab(browser: Option<&mut Browser>, change: impl FnOnce(&mut TabInfo)) {
    let Some(id) = browser.as_deref().and_then(tab_id) else { return };
    update_tab_by_id(id, change);
}

fn update_tab_by_id(id: u32, change: impl FnOnce(&mut TabInfo)) {
    let pinned = {
        let mut m = shared().meta.lock().unwrap();
        m.tabs.iter_mut().find(|t| t.id == id).is_some_and(|info| {
            change(info);
            info.pinned
        })
    };
    if pinned {
        save_pins();
    }
    broadcast_tabs();
}

/// Show one tab: the others stop painting; the shown one repaints now.
fn activate(id: u32) {
    // DevTools belong to the tab they were opened on.
    if shared().meta.lock().unwrap().active != id {
        close_devtools();
    }
    shared().meta.lock().unwrap().active = id;
    *shared().last_frame.lock().unwrap() = None;
    let tabs: Vec<(u32, Browser)> = TABS.with(|t| {
        t.borrow().iter().map(|tab| (tab.id, tab.browser.clone())).collect()
    });
    for (tab, browser) in tabs {
        if let Some(host) = browser.host() {
            let shown = tab == id;
            host.was_hidden(!shown as i32);
            if shown {
                host.was_resized();
                host.invalidate(PaintElementType::VIEW);
            }
        }
    }
    broadcast_tabs();
}

fn create_tab(url: &str) {
    create_tab_pinned(url, false);
}

fn close_devtools() {
    // `on_before_close` edits DEVTOOLS: no borrow may be held across the call.
    let tools = DEVTOOLS.with(|d| d.borrow().clone());
    if let Some(host) = tools.and_then(|b| b.host()) {
        host.close_browser(1);
    }
}

/// CEF's own DevTools window cannot render off-screen, so the DevTools
/// frontend is served by the browser's remote-debugging port (loopback only,
/// a different port every run) and shown in a second off-screen browser.
static DEBUG_PORT: AtomicU32 = AtomicU32::new(0);

/// Pages are shown as a phone would see them (all tabs).
static MOBILE: AtomicBool = AtomicBool::new(false);

const MOBILE_UA: &str = "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Mobile Safari/537.36";

/// Run a DevTools-protocol command on one page.
fn cdp(host: &BrowserHost, method: &str, fill: impl FnOnce(&DictionaryValue)) {
    let Some(mut params) = dictionary_value_create() else { return };
    fill(&params);
    host.execute_dev_tools_method(0, Some(&CefString::from(method)), Some(&mut params));
}

/// Switch one page between desktop and phone behaviour. The page's own size
/// is left alone: the window lays the page out phone-wide.
fn emulate_mobile(host: &BrowserHost, on: bool) {
    let k = |name: &str| CefString::from(name);
    if on {
        cdp(host, "Emulation.setDeviceMetricsOverride", |p| {
            p.set_int(Some(&k("width")), 0);
            p.set_int(Some(&k("height")), 0);
            p.set_int(Some(&k("deviceScaleFactor")), 0);
            p.set_bool(Some(&k("mobile")), 1);
        });
        cdp(host, "Emulation.setUserAgentOverride", |p| {
            p.set_string(Some(&k("userAgent")), Some(&k(MOBILE_UA)));
            p.set_string(Some(&k("platform")), Some(&k("Linux armv8l")));
            if let Some(mut meta) = dictionary_value_create() {
                meta.set_string(Some(&k("platform")), Some(&k("Android")));
                meta.set_string(Some(&k("platformVersion")), Some(&k("14")));
                meta.set_string(Some(&k("architecture")), Some(&k("")));
                meta.set_string(Some(&k("model")), Some(&k("Pixel 8")));
                meta.set_bool(Some(&k("mobile")), 1);
                p.set_dictionary(Some(&k("userAgentMetadata")), Some(&mut meta));
            }
        });
        cdp(host, "Emulation.setTouchEmulationEnabled", |p| {
            p.set_bool(Some(&k("enabled")), 1);
            p.set_int(Some(&k("maxTouchPoints")), 5);
        });
        cdp(host, "Emulation.setEmitTouchEventsForMouse", |p| {
            p.set_bool(Some(&k("enabled")), 1);
            p.set_string(Some(&k("configuration")), Some(&k("mobile")));
        });
    } else {
        cdp(host, "Emulation.clearDeviceMetricsOverride", |_| {});
        cdp(host, "Emulation.setUserAgentOverride", |p| {
            p.set_string(Some(&k("userAgent")), Some(&k("")));
        });
        cdp(host, "Emulation.setTouchEmulationEnabled", |p| {
            p.set_bool(Some(&k("enabled")), 0);
        });
        cdp(host, "Emulation.setEmitTouchEventsForMouse", |p| {
            p.set_bool(Some(&k("enabled")), 0);
        });
    }
}

/// The id the debugging server gives the page at `url` (`/json/list`).
fn debug_target(port: u32, url: &str, title: &str) -> Option<String> {
    use std::io::Read;
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port as u16)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
    write!(stream, "GET /json/list HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").ok()?;
    // The server may keep the connection open: stop at `Content-Length`.
    let mut reply = Vec::new();
    let mut chunk = [0u8; 4096];
    let body = loop {
        let n = stream.read(&mut chunk).ok()?;
        reply.extend_from_slice(&chunk[..n]);
        let text = String::from_utf8_lossy(&reply).into_owned();
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let want = head
                .lines()
                .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok()))
                .unwrap_or(0);
            if n == 0 || body.len() >= want {
                break body.to_string();
            }
        } else if n == 0 {
            return None;
        }
    };
    let list: serde_json::Value = serde_json::from_str(&body).ok()?;
    let pages: Vec<&serde_json::Value> =
        list.as_array()?.iter().filter(|t| t["type"] == "page").collect();
    let best = pages
        .iter()
        .find(|t| t["url"] == url && t["title"] == title)
        .or_else(|| pages.iter().find(|t| t["url"] == url))
        .or_else(|| pages.first())?;
    best["id"].as_str().map(str::to_string)
}

/// Open DevTools beside the active tab as a second off-screen browser, or
/// close them.
fn devtools(open: bool) {
    if !open {
        close_devtools();
        return;
    }
    if DEVTOOLS.with(|d| d.borrow().is_some()) {
        return;
    }
    let port = DEBUG_PORT.load(Ordering::Relaxed);
    let (url, title) = {
        let m = shared().meta.lock().unwrap();
        m.tabs
            .iter()
            .find(|t| t.id == m.active)
            .map(|t| (t.url.clone(), t.title.clone()))
            .unwrap_or_default()
    };
    // The lookup talks to our own server, which answers on the UI thread's
    // loop: keep it off that thread.
    std::thread::spawn(move || {
        let Some(id) = debug_target(port, &url, &title) else { return };
        let frontend = format!(
            "http://127.0.0.1:{port}/devtools/devtools_app.html?ws=127.0.0.1:{port}/devtools/page/{id}"
        );
        on_ui(move || {
            if DEVTOOLS.with(|d| d.borrow().is_some()) {
                return;
            }
            let window_info = WindowInfo::default().set_as_windowless(0);
            let settings = BrowserSettings {
                size: std::mem::size_of::<BrowserSettings>(),
                windowless_frame_rate: 60,
                ..Default::default()
            };
            let mut client = DevClient::new(DevRender::new(), DevLife::new(), DevMenu::new(), DevLoad::new());
            browser_host_create_browser(
                Some(&window_info),
                Some(&mut client),
                Some(&CefString::from(frontend.as_str())),
                Some(&settings),
                None,
                None,
            );
        });
    });
}

fn create_tab_pinned(url: &str, pinned: bool) {
    PENDING_PINS.with(|p| p.borrow_mut().push_back(pinned));
    let window_info = WindowInfo::default().set_as_windowless(0);
    let settings = BrowserSettings {
        size: std::mem::size_of::<BrowserSettings>(),
        windowless_frame_rate: 60,
        ..Default::default()
    };
    let mut client = HostClient::new(
        HostRender::new(),
        HostLoad::new(),
        HostDisplay::new(),
        HostLife::new(),
        HostRequest::new(),
        HostMenu::new(),
        HostDownloads::new(),
    );
    browser_host_create_browser(
        Some(&window_info),
        Some(&mut client),
        Some(&CefString::from(url)),
        Some(&settings),
        None,
        None,
    );
}

fn broadcast(event: &Event) {
    let line = encode(event);
    shared()
        .clients
        .lock()
        .unwrap()
        .retain_mut(|(_, c)| c.write_all(line.as_bytes()).is_ok());
}

static NEXT_CLIENT: AtomicU64 = AtomicU64::new(1);
/// The window whose command is running; menus and copies answer to it alone.
static CURRENT_CLIENT: AtomicU64 = AtomicU64::new(0);

fn send_to(id: u64, event: &Event) {
    let line = encode(event);
    for (cid, c) in shared().clients.lock().unwrap().iter_mut() {
        if *cid == id {
            let _ = c.write_all(line.as_bytes());
        }
    }
}

fn send_current(event: &Event) {
    send_to(CURRENT_CLIENT.load(Ordering::Relaxed), event);
}

/// `(url, path, window)` for downloads the user already chose a place for.
/// Blocked requests per host, since the host started.
static BLOCKED_HOSTS: Mutex<Vec<(String, u64)>> = Mutex::new(Vec::new());

fn note_blocked(url: &str) {
    let host = url_host(url).to_string();
    let mut hosts = BLOCKED_HOSTS.lock().unwrap();
    match hosts.iter_mut().find(|(h, _)| *h == host) {
        Some((_, n)) => *n += 1,
        None => hosts.push((host, 1)),
    }
}

fn blocked_entries() -> Vec<BlockedEntry> {
    let mut entries: Vec<BlockedEntry> = BLOCKED_HOSTS
        .lock()
        .unwrap()
        .iter()
        .map(|(host, count)| BlockedEntry { host: host.clone(), count: *count })
        .collect();
    entries.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.host.cmp(&b.host)));
    entries.truncate(100);
    entries
}

static SAVES: Mutex<Vec<(String, String, u64)>> = Mutex::new(Vec::new());

fn cef_str(s: &CefString) -> String {
    s.to_string()
}

// ---- command line / privacy ------------------------------------------------

wrap_app! {
    struct HostApp;
    impl App {
        fn on_before_command_line_processing(
            &self,
            _process_type: Option<&CefString>,
            command_line: Option<&mut CommandLine>,
        ) {
            let Some(cl) = command_line else { return };
            for sw in [
                "disable-sync",
                "disable-background-networking",
                "no-pings",
                "no-first-run",
                "disable-component-update",
                "disable-gpu",
                "disable-gpu-compositing",
                "enable-do-not-track",
            ] {
                cl.append_switch(Some(&CefString::from(sw)));
            }
            for (k, v) in [
                // No local-IP leaks through WebRTC.
                ("webrtc-ip-handling-policy", "disable_non_proxied_udp"),
                ("disable-features", "Translate,OptimizationHints,MediaRouter,InterestFeedContentSuggestions"),
            ] {
                cl.append_switch_with_value(Some(&CefString::from(k)), Some(&CefString::from(v)));
            }
        }

        fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
            Some(HostBrowserProcess::new())
        }
    }
}

wrap_browser_process_handler! {
    struct HostBrowserProcess;
    impl BrowserProcessHandler {
        fn on_context_initialized(&self) {
            // Block third-party cookies for every browser in this profile.
            if let Some(ctx) = request_context_get_global_context() {
                let mut err = CefString::default();
                let mut value = value_create().expect("value");
                value.set_bool(1);
                ctx.set_preference(Some(&CefString::from("profile.block_third_party_cookies")), Some(&mut value), Some(&mut err));
                let err = cef_str(&err);
                if !err.is_empty() {
                    eprintln!("could not block third-party cookies: {err}");
                }
            }
            // Pinned tabs come back; a blank tab is the one you land on.
            for url in saved_pins() {
                create_tab_pinned(&url, true);
            }
            create_tab(HOME_URL);
        }
    }
}

// ---- client + handlers -----------------------------------------------------

wrap_client! {
    struct HostClient {
        render: RenderHandler,
        load: LoadHandler,
        display: DisplayHandler,
        life: LifeSpanHandler,
        request: RequestHandler,
        menu: ContextMenuHandler,
        downloads: DownloadHandler,
    }
    impl Client {
        fn context_menu_handler(&self) -> Option<ContextMenuHandler> { Some(self.menu.clone()) }
        fn download_handler(&self) -> Option<DownloadHandler> { Some(self.downloads.clone()) }
        fn render_handler(&self) -> Option<RenderHandler> { Some(self.render.clone()) }
        fn load_handler(&self) -> Option<LoadHandler> { Some(self.load.clone()) }
        fn display_handler(&self) -> Option<DisplayHandler> { Some(self.display.clone()) }
        fn life_span_handler(&self) -> Option<LifeSpanHandler> { Some(self.life.clone()) }
        fn request_handler(&self) -> Option<RequestHandler> { Some(self.request.clone()) }
    }
}

/// Runs inside the DevTools frontend once it loaded: keeps it on its dark
/// theme whatever the system says (the app is dark only), and swaps its blue
/// palettes for grays. DevTools reads `--color-ref-*` before its own defaults.
const DEVTOOLS_THEME: &str = r#"(() => {
  if (localStorage.getItem('uiTheme') !== '"dark"') {
    localStorage.setItem('uiTheme', '"dark"');
    location.reload();
    return;
  }
  let css = ':root{';
  for (const n of [0, 10, 15, 20, 25, 30, 35, 40, 50, 60, 70, 80, 90, 95, 99, 100]) {
    const v = Math.round(n * 2.55);
    for (const p of ['primary', 'secondary', 'neutral-variant']) {
      css += `--color-ref-${p}${n}:rgb(${v} ${v} ${v});`;
    }
  }
  const style = document.createElement('style');
  style.textContent = css + '}';
  document.documentElement.appendChild(style);
})();"#;

wrap_load_handler! {
    struct DevLoad;
    impl LoadHandler {
        fn on_load_end(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            _http_status_code: ::std::os::raw::c_int,
        ) {
            if let Some(f) = frame
                && f.is_main() != 0
            {
                f.execute_java_script(Some(&CefString::from(DEVTOOLS_THEME)), Some(&CefString::from("isengard://theme")), 0);
            }
        }
    }
}

wrap_client! {
    struct DevClient {
        render: RenderHandler,
        life: LifeSpanHandler,
        menu: ContextMenuHandler,
        load: LoadHandler,
    }
    impl Client {
        fn load_handler(&self) -> Option<LoadHandler> { Some(self.load.clone()) }
        fn render_handler(&self) -> Option<RenderHandler> { Some(self.render.clone()) }
        fn life_span_handler(&self) -> Option<LifeSpanHandler> { Some(self.life.clone()) }
        fn context_menu_handler(&self) -> Option<ContextMenuHandler> { Some(self.menu.clone()) }
    }
}

wrap_life_span_handler! {
    struct DevLife;
    impl LifeSpanHandler {
        fn on_after_created(&self, browser: Option<&mut Browser>) {
            let Some(b) = browser else { return };
            DEVTOOLS.with(|d| *d.borrow_mut() = Some(b.clone()));
            if let Some(host) = b.host() {
                host.was_resized();
                host.invalidate(PaintElementType::VIEW);
            }
            broadcast(&Event::DevTools { open: true });
        }

        fn on_before_close(&self, _browser: Option<&mut Browser>) {
            DEVTOOLS.with(|d| *d.borrow_mut() = None);
            *shared().dt_last.lock().unwrap() = None;
            broadcast(&Event::DevTools { open: false });
        }
    }
}

// The pane has no native menu; CEF's own would need a window.
wrap_context_menu_handler! {
    struct DevMenu;
    impl ContextMenuHandler {
        fn run_context_menu(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _params: Option<&mut ContextMenuParams>,
            _model: Option<&mut MenuModel>,
            callback: Option<&mut RunContextMenuCallback>,
        ) -> ::std::os::raw::c_int {
            if let Some(callback) = callback {
                callback.cancel();
            }
            1
        }
    }
}

wrap_render_handler! {
    struct DevRender;
    impl RenderHandler {
        fn view_rect(&self, _browser: Option<&mut Browser>, rect: Option<&mut Rect>) {
            if let Some(r) = rect {
                r.x = 0;
                r.y = 0;
                r.width = shared().dt_width.load(Ordering::Relaxed) as i32;
                r.height = shared().dt_height.load(Ordering::Relaxed) as i32;
            }
        }

        fn on_paint(
            &self,
            _browser: Option<&mut Browser>,
            type_: PaintElementType,
            _dirty_rects: Option<&[Rect]>,
            buffer: *const u8,
            width: ::std::os::raw::c_int,
            height: ::std::os::raw::c_int,
        ) {
            if type_ != PaintElementType::VIEW || buffer.is_null() || width <= 0 || height <= 0 {
                return;
            }
            let bytes = width as usize * height as usize * 4;
            if frame::HEADER + bytes > frame::MAX_BYTES {
                return;
            }
            let sh = shared();
            let seq = sh.dt_seq.fetch_add(1, Ordering::Relaxed) + 1;
            {
                let mut map = sh.dt_frame.lock().unwrap();
                // SAFETY: CEF hands us `width * height` BGRA pixels.
                let pixels = unsafe { std::slice::from_raw_parts(buffer, bytes) };
                map[frame::HEADER..frame::HEADER + bytes].copy_from_slice(pixels);
                frame::write_header(&mut map, seq, width as u32, height as u32);
            }
            let ev = Event::DevToolsFrame { seq, width: width as u32, height: height as u32 };
            *sh.dt_last.lock().unwrap() = Some(ev.clone());
            broadcast(&ev);
        }
    }
}

wrap_life_span_handler! {
    struct HostLife;
    impl LifeSpanHandler {
        fn on_after_created(&self, browser: Option<&mut Browser>) {
            let Some(b) = browser else { return };
            let id = {
                let mut m = shared().meta.lock().unwrap();
                m.next_id += 1;
                let id = m.next_id;
                let pinned = PENDING_PINS
                    .with(|p| p.borrow_mut().pop_front())
                    .unwrap_or(false);
                let tab = TabInfo { id, pinned, ..Default::default() };
                let at = if pinned {
                    m.tabs.iter().take_while(|t| t.pinned).count()
                } else {
                    m.tabs.len()
                };
                m.tabs.insert(at, tab);
                id
            };
            TABS.with(|t| t.borrow_mut().push(Tab { id, browser: b.clone() }));
            if MOBILE.load(Ordering::Relaxed)
                && let Some(host) = b.host()
            {
                emulate_mobile(&host, true);
            }
            // A new tab is always one the user asked for: show it.
            activate(id);
        }

        fn on_before_close(&self, browser: Option<&mut Browser>) {
            let Some(id) = browser.as_deref().and_then(tab_id) else { return };
            TABS.with(|t| t.borrow_mut().retain(|tab| tab.id != id));
            let (was_active, next) = {
                let mut m = shared().meta.lock().unwrap();
                let at = m.tabs.iter().position(|t| t.id == id).unwrap_or(0);
                m.tabs.retain(|t| t.id != id);
                let next = m.tabs.get(at.min(m.tabs.len().saturating_sub(1))).map(|t| t.id);
                (m.active == id, next)
            };
            save_pins();
            match next {
                Some(next) if was_active => activate(next),
                Some(_) => broadcast_tabs(),
                None if !CLOSING.load(Ordering::Relaxed) => create_tab(HOME_URL),
                None => {}
            }
        }

        // Pages that ask for a new window get a new tab.
        fn on_before_popup(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _popup_id: ::std::os::raw::c_int,
            target_url: Option<&CefString>,
            _target_frame_name: Option<&CefString>,
            _target_disposition: WindowOpenDisposition,
            _user_gesture: ::std::os::raw::c_int,
            _popup_features: Option<&PopupFeatures>,
            _window_info: Option<&mut WindowInfo>,
            _client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>,
            _no_javascript_access: Option<&mut ::std::os::raw::c_int>,
        ) -> ::std::os::raw::c_int {
            let url = target_url.map(cef_str).unwrap_or_default();
            on_ui(move || create_tab(&url));
            1
        }
    }
}

wrap_render_handler! {
    struct HostRender;
    impl RenderHandler {
        fn view_rect(&self, _browser: Option<&mut Browser>, rect: Option<&mut Rect>) {
            if let Some(r) = rect {
                r.x = 0;
                r.y = 0;
                r.width = shared().width.load(Ordering::Relaxed) as i32;
                r.height = shared().height.load(Ordering::Relaxed) as i32;
            }
        }

        fn on_paint(
            &self,
            browser: Option<&mut Browser>,
            type_: PaintElementType,
            _dirty_rects: Option<&[Rect]>,
            buffer: *const u8,
            width: ::std::os::raw::c_int,
            height: ::std::os::raw::c_int,
        ) {
            if type_ != PaintElementType::VIEW || buffer.is_null() || width <= 0 || height <= 0 {
                return;
            }
            // Only the tab being shown paints into the shared frame.
            if browser.as_deref().and_then(tab_id) != Some(active_id()) {
                return;
            }
            let bytes = width as usize * height as usize * 4;
            if frame::HEADER + bytes > frame::MAX_BYTES {
                return;
            }
            let sh = shared();
            let seq = sh.seq.fetch_add(1, Ordering::Relaxed) + 1;
            {
                let mut map = sh.frame.lock().unwrap();
                // SAFETY: CEF hands us `width * height` BGRA pixels.
                let pixels = unsafe { std::slice::from_raw_parts(buffer, bytes) };
                map[frame::HEADER..frame::HEADER + bytes].copy_from_slice(pixels);
                frame::write_header(&mut map, seq, width as u32, height as u32);
            }
            let ev = Event::Frame { seq, width: width as u32, height: height as u32 };
            *sh.last_frame.lock().unwrap() = Some(ev.clone());
            broadcast(&ev);
        }
    }
}

wrap_load_handler! {
    struct HostLoad;
    impl LoadHandler {
        fn on_loading_state_change(
            &self,
            browser: Option<&mut Browser>,
            is_loading: ::std::os::raw::c_int,
            can_go_back: ::std::os::raw::c_int,
            can_go_forward: ::std::os::raw::c_int,
        ) {
            update_tab(browser, |s| {
                s.loading = is_loading != 0;
                s.can_back = can_go_back != 0;
                s.can_forward = can_go_forward != 0;
            });
        }
    }
}

wrap_display_handler! {
    struct HostDisplay;
    impl DisplayHandler {
        fn on_address_change(&self, b: Option<&mut Browser>, frame: Option<&mut Frame>, url: Option<&CefString>) {
            if let (Some(f), Some(url)) = (frame, url)
                && f.is_main() != 0
            {
                let url = cef_str(url);
                update_tab(b, |s| {
                    // A new site must not show the old site's icon while its own loads.
                    if url_host(&s.url) != url_host(&url) {
                        s.favicon.clear();
                    }
                    s.url = url;
                });
            }
        }
        fn on_cursor_change(
            &self,
            browser: Option<&mut Browser>,
            _cursor: ::std::os::raw::c_ulong,
            type_: CursorType,
            _custom: Option<&CursorInfo>,
        ) -> ::std::os::raw::c_int {
            if browser.as_deref().and_then(tab_id) == Some(active_id()) {
                broadcast(&Event::Cursor { kind: cursor_kind(type_) });
            }
            1
        }
        fn on_favicon_urlchange(&self, b: Option<&mut Browser>, icon_urls: Option<&mut CefStringList>) {
            let (Some(b), Some(icon_urls)) = (b, icon_urls) else { return };
            let Some(id) = tab_id(b) else { return };
            let Some(url) = std::mem::take(icon_urls).into_iter().next() else {
                update_tab_by_id(id, |s| s.favicon.clear());
                return;
            };
            let browser = b.clone();
            on_ui(move || {
                if let Some(host) = browser.host() {
                    let mut cb = FaviconFetch::new(id, url.clone());
                    host.download_image(Some(&CefString::from(url.as_str())), 1, 32, 0, Some(&mut cb));
                }
            });
        }
        fn on_title_change(&self, b: Option<&mut Browser>, title: Option<&CefString>) {
            if let Some(t) = title {
                let t = cef_str(t);
                update_tab(b, |s| s.title = t);
            }
        }
    }
}

wrap_request_handler! {
    struct HostRequest;
    impl RequestHandler {
        fn resource_request_handler(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _request: Option<&mut Request>,
            _is_navigation: ::std::os::raw::c_int,
            _is_download: ::std::os::raw::c_int,
            _request_initiator: Option<&CefString>,
            _disable_default_handling: Option<&mut ::std::os::raw::c_int>,
        ) -> Option<ResourceRequestHandler> {
            Some(HostResources::new())
        }
    }
}

fn adblock_kind(t: ResourceType) -> &'static str {
    match t {
        ResourceType::MAIN_FRAME => "document",
        ResourceType::SUB_FRAME => "subdocument",
        ResourceType::STYLESHEET => "stylesheet",
        ResourceType::SCRIPT => "script",
        ResourceType::IMAGE | ResourceType::FAVICON => "image",
        ResourceType::FONT_RESOURCE => "font",
        ResourceType::MEDIA => "media",
        ResourceType::XHR => "xhr",
        ResourceType::PING => "ping",
        ResourceType::OBJECT | ResourceType::PLUGIN_RESOURCE => "object",
        _ => "other",
    }
}

wrap_resource_request_handler! {
    struct HostResources;
    impl ResourceRequestHandler {
        fn on_before_resource_load(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            request: Option<&mut Request>,
            _callback: Option<&mut Callback>,
        ) -> ReturnValue {
            let Some(request) = request else { return ReturnValue::CONTINUE };
            // Global Privacy Control + Do Not Track on every request.
            request.set_header_by_name(Some(&CefString::from("Sec-GPC")), Some(&CefString::from("1")), 1);
            request.set_header_by_name(Some(&CefString::from("DNT")), Some(&CefString::from("1")), 1);
            let kind = request.resource_type();
            if kind == ResourceType::MAIN_FRAME {
                return ReturnValue::CONTINUE;
            }
            let url = cef_str(&CefString::from(&request.url()));
            let source = frame
                .map(|f| cef_str(&CefString::from(&f.url())))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| url.clone());
            if adblock::should_block(&url, &source, adblock_kind(kind)) {
                note_blocked(&url);
                let count = shared().blocked.fetch_add(1, Ordering::Relaxed) + 1;
                broadcast(&Event::Blocked { count });
                return ReturnValue::CANCEL;
            }
            ReturnValue::CONTINUE
        }
    }
}

fn cursor_kind(t: CursorType) -> CursorKind {
    match t {
        CursorType::HAND => CursorKind::Hand,
        CursorType::IBEAM | CursorType::VERTICALTEXT => CursorKind::Text,
        CursorType::CROSS => CursorKind::Cross,
        CursorType::EASTRESIZE
        | CursorType::WESTRESIZE
        | CursorType::EASTWESTRESIZE
        | CursorType::COLUMNRESIZE => CursorKind::ResizeH,
        CursorType::NORTHRESIZE
        | CursorType::SOUTHRESIZE
        | CursorType::NORTHSOUTHRESIZE
        | CursorType::ROWRESIZE => CursorKind::ResizeV,
        CursorType::NORTHEASTRESIZE
        | CursorType::SOUTHWESTRESIZE
        | CursorType::NORTHEASTSOUTHWESTRESIZE => CursorKind::ResizeNesw,
        CursorType::NORTHWESTRESIZE
        | CursorType::SOUTHEASTRESIZE
        | CursorType::NORTHWESTSOUTHEASTRESIZE => CursorKind::ResizeNwse,
        CursorType::MOVE => CursorKind::Move,
        CursorType::NOTALLOWED | CursorType::NODROP => CursorKind::NotAllowed,
        CursorType::GRAB => CursorKind::Grab,
        CursorType::GRABBING => CursorKind::Grabbing,
        CursorType::WAIT | CursorType::PROGRESS => CursorKind::Wait,
        _ => CursorKind::Arrow,
    }
}

// ---- context menu ----------------------------------------------------------

fn userfree(s: CefStringUserfree) -> String {
    cef_str(&CefString::from(&s))
}

fn item(label: &str, action: MenuAction, enabled: bool) -> MenuEntry {
    MenuEntry::Item { label: label.into(), action, enabled }
}

wrap_context_menu_handler! {
    struct HostMenu;
    impl ContextMenuHandler {
        // The window draws the menu, so CEF's own is cancelled; what is under
        // the pointer is sent as a list of entries to the window that clicked.
        fn run_context_menu(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            params: Option<&mut ContextMenuParams>,
            _model: Option<&mut MenuModel>,
            callback: Option<&mut RunContextMenuCallback>,
        ) -> ::std::os::raw::c_int {
            let (Some(params), Some(callback)) = (params, callback) else { return 0 };
            let link = userfree(params.link_url());
            let source = userfree(params.source_url());
            let selection = userfree(params.selection_text());
            let page = userfree(params.page_url());
            let editable = params.is_editable() != 0;
            let is_image = params.media_type() == ContextMenuMediaType::IMAGE && !source.is_empty();
            callback.cancel();

            let (can_back, can_forward) = {
                let m = shared().meta.lock().unwrap();
                m.tabs
                    .iter()
                    .find(|t| t.id == m.active)
                    .map(|t| (t.can_back, t.can_forward))
                    .unwrap_or_default()
            };
            let mut e: Vec<MenuEntry> = Vec::new();
            let group = |entries: Vec<MenuEntry>, e: &mut Vec<MenuEntry>| {
                if entries.is_empty() {
                    return;
                }
                if !e.is_empty() {
                    e.push(MenuEntry::Separator);
                }
                e.extend(entries);
            };
            if editable {
                group(vec![
                    item("Cut", MenuAction::Edit { op: EditOp::Cut }, true),
                    item("Copy", MenuAction::Edit { op: EditOp::Copy }, true),
                    item("Paste", MenuAction::Edit { op: EditOp::Paste }, true),
                    item("Select all", MenuAction::Edit { op: EditOp::SelectAll }, true),
                ], &mut e);
            } else if !selection.is_empty() {
                group(vec![item("Copy", MenuAction::CopyText { text: selection }, true)], &mut e);
            }
            if !link.is_empty() {
                group(vec![
                    item("Open link in new tab", MenuAction::OpenInNewTab { url: link.clone() }, true),
                    item("Copy link address", MenuAction::CopyText { text: link.clone() }, true),
                    item("Save link as…", MenuAction::SaveAs { url: link }, true),
                ], &mut e);
            }
            if is_image {
                group(vec![
                    item("Open image in new tab", MenuAction::OpenInNewTab { url: source.clone() }, true),
                    item("Copy image", MenuAction::CopyImage { url: source.clone() }, true),
                    item("Copy image address", MenuAction::CopyText { text: source.clone() }, true),
                    item("Save image as…", MenuAction::SaveAs { url: source }, true),
                ], &mut e);
            }
            group(vec![
                item("Back", MenuAction::Back, can_back),
                item("Forward", MenuAction::Forward, can_forward),
                item("Reload", MenuAction::Reload, true),
            ], &mut e);
            let mut page_items = Vec::new();
            if !editable {
                page_items.push(item("Select all", MenuAction::Edit { op: EditOp::SelectAll }, true));
            }
            if !page.is_empty() && !page.starts_with("view-source:") {
                page_items.push(item(
                    "View page source",
                    MenuAction::OpenInNewTab { url: format!("view-source:{page}") },
                    true,
                ));
            }
            group(page_items, &mut e);
            group(vec![item("Inspect", MenuAction::Inspect, true)], &mut e);
            send_current(&Event::ContextMenu { entries: e });
            1
        }
    }
}

// ---- downloads and image copy ---------------------------------------------

/// `~/Downloads/<name>`, or `name (2)` … when that exists.
fn download_path(name: &str) -> String {
    let dir = dirs::download_dir().unwrap_or_else(std::env::temp_dir);
    let name = if name.is_empty() { "download" } else { name };
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.to_string(), String::new()),
    };
    let mut path = dir.join(name);
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    path.to_string_lossy().into_owned()
}

wrap_download_handler! {
    struct HostDownloads;
    impl DownloadHandler {
        fn can_download(
            &self,
            _browser: Option<&mut Browser>,
            _url: Option<&CefString>,
            _method: Option<&CefString>,
        ) -> ::std::os::raw::c_int {
            1
        }

        fn on_before_download(
            &self,
            _browser: Option<&mut Browser>,
            item: Option<&mut DownloadItem>,
            suggested: Option<&CefString>,
            callback: Option<&mut BeforeDownloadCallback>,
        ) -> ::std::os::raw::c_int {
            let (Some(item), Some(callback)) = (item, callback) else { return 0 };
            let url = userfree(item.url());
            let chosen = {
                let mut saves = SAVES.lock().unwrap();
                saves.iter().position(|(u, _, _)| *u == url).map(|i| saves.remove(i))
            };
            // A save the user placed goes there; a page's own download goes to Downloads.
            let path = match chosen {
                Some((_, path, _)) => path,
                None => download_path(&suggested.map(cef_str).unwrap_or_default()),
            };
            callback.cont(Some(&CefString::from(path.as_str())), 0);
            1
        }

        fn on_download_updated(
            &self,
            _browser: Option<&mut Browser>,
            item: Option<&mut DownloadItem>,
            _callback: Option<&mut DownloadItemCallback>,
        ) {
            if let Some(item) = item
                && item.is_complete() != 0
            {
                send_current(&Event::Saved { path: userfree(item.full_path()) });
            }
        }
    }
}

/// `host` part of an address ("" when there is none).
fn url_host(url: &str) -> &str {
    url.split_once("://")
        .map(|(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or(""))
        .unwrap_or("")
}

wrap_download_image_callback! {
    struct FaviconFetch {
        tab: u32,
        url: String,
    }
    impl DownloadImageCallback {
        fn on_download_image_finished(
            &self,
            _url: Option<&CefString>,
            _status: ::std::os::raw::c_int,
            image: Option<&mut Image>,
        ) {
            let (mut w, mut h) = (0, 0);
            let png = image.and_then(|i| i.as_png(1.0, 1, Some(&mut w), Some(&mut h)));
            let path = png.and_then(|png| {
                let mut bytes = vec![0u8; png.size()];
                png.data(Some(&mut bytes), 0);
                // Named by the icon's address, so a changed icon is a new file and
                // the window's image cache never shows a stale one.
                let mut hasher = std::hash::DefaultHasher::new();
                std::hash::Hash::hash(&self.url, &mut hasher);
                let path = browser_proto::favicon_dir()
                    .join(format!("{:016x}.png", std::hash::Hasher::finish(&hasher)));
                std::fs::write(&path, bytes).ok()?;
                Some(path.to_string_lossy().into_owned())
            });
            update_tab_by_id(self.tab, |s| s.favicon = path.unwrap_or_default());
        }
    }
}

wrap_download_image_callback! {
    struct ImageCopy {
        window: u64,
    }
    impl DownloadImageCallback {
        fn on_download_image_finished(
            &self,
            _url: Option<&CefString>,
            _status: ::std::os::raw::c_int,
            image: Option<&mut Image>,
        ) {
            let Some(image) = image else { return };
            let (mut w, mut h) = (0, 0);
            let Some(png) = image.as_png(1.0, 1, Some(&mut w), Some(&mut h)) else { return };
            let mut bytes = vec![0u8; png.size()];
            png.data(Some(&mut bytes), 0);
            let path = browser_proto::data_dir().join("clip.png");
            if std::fs::write(&path, bytes).is_ok() {
                send_to(self.window, &Event::CopyImage { path: path.to_string_lossy().into_owned() });
            }
        }
    }
}

// ---- commands from the windows --------------------------------------------

type Job = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;

wrap_task! {
    struct RunTask {
        job: Job,
    }
    impl Task {
        fn execute(&self) {
            if let Some(job) = self.job.lock().unwrap().take() {
                job();
            }
        }
    }
}

fn on_ui(job: impl FnOnce() + Send + 'static) {
    let mut task = RunTask::new(Arc::new(Mutex::new(Some(Box::new(job)))));
    post_task(ThreadId::UI, Some(&mut task));
}

fn mouse(x: i32, y: i32) -> MouseEvent {
    MouseEvent { x, y, modifiers: 0 }
}

/// Pointer, keyboard and focus input for one browser (the page or its DevTools).
fn input(host: &BrowserHost, cmd: Command) {
    match cmd {
        Command::MouseMove { x, y } => host.send_mouse_move_event(Some(&mouse(x, y)), 0),
        Command::MouseButton { x, y, button, down, clicks } => {
            let kind = match button {
                Button::Left => MouseButtonType::LEFT,
                Button::Middle => MouseButtonType::MIDDLE,
                Button::Right => MouseButtonType::RIGHT,
            };
            host.send_mouse_click_event(Some(&mouse(x, y)), kind, (!down) as i32, clicks);
        }
        Command::Wheel { x, y, dx, dy } => {
            host.send_mouse_wheel_event(Some(&mouse(x, y)), dx, dy)
        }
        Command::Key { code, text, down, mods } => {
            let base = KeyEvent {
                size: std::mem::size_of::<KeyEvent>(),
                modifiers: mods,
                windows_key_code: code,
                native_key_code: code,
                ..Default::default()
            };
            if down {
                host.send_key_event(Some(&KeyEvent { type_: KeyEventType::RAWKEYDOWN, ..base.clone() }));
                if let Some(ch) = text.and_then(|t| t.encode_utf16().next()) {
                    // A CHAR event carries the character itself as its key code.
                    host.send_key_event(Some(&KeyEvent {
                        type_: KeyEventType::CHAR,
                        windows_key_code: ch as i32,
                        character: ch,
                        unmodified_character: ch,
                        ..base
                    }));
                }
            } else {
                host.send_key_event(Some(&KeyEvent { type_: KeyEventType::KEYUP, ..base }));
            }
        }
        Command::Focus { focused } => host.set_focus(focused as i32),
        _ => {}
    }
}

fn apply(cmd: Command) {
    // Tab management first; everything else acts on the active tab.
    match &cmd {
        Command::NewTab { url } => {
            create_tab(url.as_deref().unwrap_or(HOME_URL));
            return;
        }
        Command::SelectTab { id } => {
            if shared().meta.lock().unwrap().tabs.iter().any(|t| t.id == *id) {
                activate(*id);
            }
            return;
        }
        Command::PinTab { id, pinned } => {
            set_pinned(*id, *pinned);
            return;
        }
        Command::BlockedList => {
            send_current(&Event::BlockedList { entries: blocked_entries() });
            return;
        }
        Command::DevTools { open } => {
            devtools(*open);
            return;
        }
        Command::Mobile { on } => {
            MOBILE.store(*on, Ordering::Relaxed);
            let hosts: Vec<BrowserHost> = TABS.with(|t| {
                t.borrow().iter().filter_map(|tab| tab.browser.host()).collect()
            });
            for host in hosts {
                emulate_mobile(&host, *on);
            }
            broadcast(&Event::Mobile { on: *on });
            return;
        }
        Command::DevToolsResize { width, height } => {
            let sh = shared();
            sh.dt_width.store((*width).clamp(64, 3840), Ordering::Relaxed);
            sh.dt_height.store((*height).clamp(64, 2160), Ordering::Relaxed);
            let tools = DEVTOOLS.with(|d| d.borrow().clone());
            if let Some(host) = tools.and_then(|b| b.host()) {
                host.was_resized();
            }
            return;
        }
        Command::DevToolsInput { cmd } => {
            let tools = DEVTOOLS.with(|d| d.borrow().clone());
            if let Some(host) = tools.and_then(|b| b.host()) {
                input(&host, (**cmd).clone());
            }
            return;
        }
        Command::CloseTab { id } => {
            // CEF calls `on_before_close` from inside `close_browser`, which
            // edits TABS: no borrow may be held across the call.
            let host = TABS.with(|t| {
                t.borrow()
                    .iter()
                    .find(|tab| tab.id == *id)
                    .and_then(|tab| tab.browser.host())
            });
            if let Some(host) = host {
                host.close_browser(1);
            }
            return;
        }
        _ => {}
    }
    let active = active_id();
    let browser = TABS.with(|t| t.borrow().iter().find(|tab| tab.id == active).map(|tab| tab.browser.clone()));
    {
        let Some(browser) = browser.as_ref() else { return };
        let Some(host) = browser.host() else { return };
        match cmd {
            Command::NewTab { .. }
            | Command::SelectTab { .. }
            | Command::CloseTab { .. }
            | Command::PinTab { .. }
            | Command::DevTools { .. }
            | Command::Mobile { .. }
            | Command::DevToolsResize { .. }
            | Command::DevToolsInput { .. }
            | Command::BlockedList => {}
            Command::Save { url, path } => {
                SAVES.lock().unwrap().push((url.clone(), path, CURRENT_CLIENT.load(Ordering::Relaxed)));
                host.start_download(Some(&CefString::from(url.as_str())));
            }
            Command::CopyImage { url } => {
                let mut cb = ImageCopy::new(CURRENT_CLIENT.load(Ordering::Relaxed));
                host.download_image(Some(&CefString::from(url.as_str())), 0, 0, 0, Some(&mut cb));
            }
            Command::Edit { op } => {
                if let Some(frame) = browser.focused_frame() {
                    match op {
                        EditOp::Cut => frame.cut(),
                        EditOp::Copy => frame.copy(),
                        EditOp::Paste => frame.paste(),
                        EditOp::SelectAll => frame.select_all(),
                    }
                }
            }
            Command::Navigate { url } => {
                if let Some(f) = browser.main_frame() {
                    f.load_url(Some(&CefString::from(url.as_str())));
                }
            }
            Command::Back => browser.go_back(),
            Command::Forward => browser.go_forward(),
            Command::Reload => browser.reload(),
            Command::Resize { width, height } => {
                let sh = shared();
                sh.width.store(width.clamp(64, 3840), Ordering::Relaxed);
                sh.height.store(height.clamp(64, 2160), Ordering::Relaxed);
                // Every tab shares the view size; hidden ones catch up when shown.
                host.was_resized();
            }
            cmd @ (Command::MouseMove { .. }
            | Command::MouseButton { .. }
            | Command::Wheel { .. }
            | Command::Key { .. }
            | Command::Focus { .. }) => input(&host, cmd),
        }
    }
}

// ---- socket server ---------------------------------------------------------

fn serve(listener: UnixListener) {
    for stream in listener.incoming().flatten() {
        let Ok(mut writer) = stream.try_clone() else { continue };
        let sh = shared();
        // A new window gets the current page and frame first.
        let (tabs, active) = {
            let m = sh.meta.lock().unwrap();
            (m.tabs.clone(), m.active)
        };
        let _ = writer.write_all(encode(&Event::Tabs { tabs, active }).as_bytes());
        if let Some(f) = sh.last_frame.lock().unwrap().clone() {
            let _ = writer.write_all(encode(&f).as_bytes());
        }
        if MOBILE.load(Ordering::Relaxed) {
            let _ = writer.write_all(encode(&Event::Mobile { on: true }).as_bytes());
        }
        if let Some(f) = sh.dt_last.lock().unwrap().clone() {
            let _ = writer.write_all(encode(&Event::DevTools { open: true }).as_bytes());
            let _ = writer.write_all(encode(&f).as_bytes());
        }
        let _ = writer.write_all(
            encode(&Event::Blocked { count: sh.blocked.load(Ordering::Relaxed) }).as_bytes(),
        );
        let _ = writer.set_write_timeout(Some(Duration::from_secs(2)));
        let id = NEXT_CLIENT.fetch_add(1, Ordering::Relaxed);
        sh.clients.lock().unwrap().push((id, writer));
        std::thread::spawn(move || {
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                if let Some(cmd) = decode::<Command>(&line) {
                    on_ui(move || {
                        CURRENT_CLIENT.store(id, Ordering::Relaxed);
                        apply(cmd);
                    });
                }
            }
            on_ui(|| {});
            std::thread::spawn(reap_when_empty);
        });
    }
}

/// After a window leaves: if nobody is connected for a grace period, quit.
fn reap_when_empty() {
    std::thread::sleep(Duration::from_secs(8));
    let sh = shared();
    let mut clients = sh.clients.lock().unwrap();
    clients.retain(|(_, c)| c.peer_addr().is_ok() && c.take_error().ok().flatten().is_none());
    // A dead peer only shows up on write; probe with an empty-ish event.
    let probe = encode(&Event::Blocked { count: sh.blocked.load(Ordering::Relaxed) });
    clients.retain_mut(|(_, c)| c.write_all(probe.as_bytes()).is_ok());
    if clients.is_empty() {
        drop(clients);
        CLOSING.store(true, Ordering::Relaxed);
        on_ui(quit_message_loop);
    }
}

fn bind() -> Option<UnixListener> {
    let path = browser_proto::socket_path();
    std::fs::create_dir_all(path.parent()?).ok()?;
    if UnixStream::connect(&path).is_ok() {
        return None; // another host is already serving
    }
    let _ = std::fs::remove_file(&path);
    UnixListener::bind(&path).ok()
}

fn open_frame_file(path: std::path::PathBuf) -> MmapMut {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(&path)
        .expect("frame file");
    file.set_len(frame::MAX_BYTES as u64).expect("frame file size");
    // SAFETY: only this process writes the file; readers map it read-only.
    unsafe { MmapMut::map_mut(&file).expect("map frame file") }
}

fn main() {
    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
    let args = args::Args::new();
    let mut app = HostApp::new();

    // CEF re-executes this binary for its renderer / GPU / utility processes.
    let code = execute_process(Some(args.as_main_args()), Some(&mut app), std::ptr::null_mut());
    if code >= 0 {
        std::process::exit(code);
    }

    let Some(listener) = bind() else {
        eprintln!("isengard-browser: already running");
        return;
    };
    let _ = SHARED.set(Shared {
        clients: Mutex::new(Vec::new()),
        meta: Mutex::new(Meta::default()),
        last_frame: Mutex::new(None),
        frame: Mutex::new(open_frame_file(browser_proto::frame_path())),
        seq: AtomicU64::new(0),
        blocked: AtomicU64::new(0),
        width: AtomicU32::new(1024),
        height: AtomicU32::new(768),
        dt_frame: Mutex::new(open_frame_file(browser_proto::devtools_frame_path())),
        dt_seq: AtomicU64::new(0),
        dt_width: AtomicU32::new(600),
        dt_height: AtomicU32::new(768),
        dt_last: Mutex::new(None),
    });
    adblock::start();

    let profile = browser_proto::data_dir().join("profile");
    let _ = std::fs::create_dir_all(&profile);
    let _ = std::fs::create_dir_all(browser_proto::favicon_dir());
    // Resources sit beside the executable (the build copies them there; a
    // packaged host ships them the same way).
    let cef_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|p| p.to_path_buf()))
        .filter(|dir| dir.join("icudtl.dat").exists())
        .map(|dir| dir.to_string_lossy().into_owned())
        .or_else(|| std::env::var("CEF_PATH").ok())
        .unwrap_or_default();
    // A free loopback port for the DevTools frontend (see `DEBUG_PORT`).
    let port = std::net::TcpListener::bind(("127.0.0.1", 0))
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .unwrap_or(0);
    DEBUG_PORT.store(port as u32, Ordering::Relaxed);
    let settings = Settings {
        size: std::mem::size_of::<Settings>(),
        remote_debugging_port: port as i32,
        no_sandbox: 1,
        windowless_rendering_enabled: 1,
        root_cache_path: CefString::from(profile.to_string_lossy().as_ref()),
        cache_path: CefString::from(profile.to_string_lossy().as_ref()),
        persist_session_cookies: 1,
        resources_dir_path: CefString::from(cef_dir.as_str()),
        locales_dir_path: CefString::from(format!("{cef_dir}/locales").as_str()),
        log_severity: LogSeverity::WARNING,
        ..Default::default()
    };
    if initialize(Some(args.as_main_args()), Some(&settings), Some(&mut app), std::ptr::null_mut()) != 1 {
        eprintln!("isengard-browser: CEF failed to initialize");
        std::process::exit(1);
    }

    std::thread::spawn(move || serve(listener));
    run_message_loop();
    shutdown();
    let _ = std::fs::remove_file(browser_proto::socket_path());
}
