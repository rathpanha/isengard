//! `isengard-browser`: the one Chromium (CEF) process every Isengard window
//! shares. It renders off-screen into a memory-mapped frame file and talks to
//! the windows over a Unix socket (`browser-proto`). It exits when the last
//! window disconnects.
mod adblock;

use browser_proto::{Button, Command, Event, TabInfo, decode, encode, frame};
use cef::*;
use memmap2::MmapMut;
use std::cell::RefCell;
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
    clients: Mutex<Vec<UnixStream>>,
    meta: Mutex<Meta>,
    last_frame: Mutex<Option<Event>>,
    frame: Mutex<MmapMut>,
    seq: AtomicU64,
    blocked: AtomicU64,
    width: AtomicU32,
    height: AtomicU32,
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
    {
        let mut m = shared().meta.lock().unwrap();
        if let Some(info) = m.tabs.iter_mut().find(|t| t.id == id) {
            change(info);
        }
    }
    broadcast_tabs();
}

/// Show one tab: the others stop painting; the shown one repaints now.
fn activate(id: u32) {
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
        .retain_mut(|c| c.write_all(line.as_bytes()).is_ok());
}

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
    }
    impl Client {
        fn render_handler(&self) -> Option<RenderHandler> { Some(self.render.clone()) }
        fn load_handler(&self) -> Option<LoadHandler> { Some(self.load.clone()) }
        fn display_handler(&self) -> Option<DisplayHandler> { Some(self.display.clone()) }
        fn life_span_handler(&self) -> Option<LifeSpanHandler> { Some(self.life.clone()) }
        fn request_handler(&self) -> Option<RequestHandler> { Some(self.request.clone()) }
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
                m.tabs.push(TabInfo { id, ..Default::default() });
                id
            };
            TABS.with(|t| t.borrow_mut().push(Tab { id, browser: b.clone() }));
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
                update_tab(b, |s| s.url = url);
            }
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
                let count = shared().blocked.fetch_add(1, Ordering::Relaxed) + 1;
                broadcast(&Event::Blocked { count });
                return ReturnValue::CANCEL;
            }
            ReturnValue::CONTINUE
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
            Command::NewTab { .. } | Command::SelectTab { .. } | Command::CloseTab { .. } => {}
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
        let _ = writer.write_all(
            encode(&Event::Blocked { count: sh.blocked.load(Ordering::Relaxed) }).as_bytes(),
        );
        let _ = writer.set_write_timeout(Some(Duration::from_secs(2)));
        sh.clients.lock().unwrap().push(writer);
        std::thread::spawn(move || {
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                if let Some(cmd) = decode::<Command>(&line) {
                    on_ui(move || apply(cmd));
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
    clients.retain(|c| c.peer_addr().is_ok() && c.take_error().ok().flatten().is_none());
    // A dead peer only shows up on write; probe with an empty-ish event.
    let probe = encode(&Event::Blocked { count: sh.blocked.load(Ordering::Relaxed) });
    clients.retain_mut(|c| c.write_all(probe.as_bytes()).is_ok());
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

fn open_frame_file() -> MmapMut {
    let path = browser_proto::frame_path();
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
        frame: Mutex::new(open_frame_file()),
        seq: AtomicU64::new(0),
        blocked: AtomicU64::new(0),
        width: AtomicU32::new(1024),
        height: AtomicU32::new(768),
    });
    adblock::start();

    let profile = browser_proto::data_dir().join("profile");
    let _ = std::fs::create_dir_all(&profile);
    // Resources sit beside the executable (the build copies them there; a
    // packaged host ships them the same way).
    let cef_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|p| p.to_path_buf()))
        .filter(|dir| dir.join("icudtl.dat").exists())
        .map(|dir| dir.to_string_lossy().into_owned())
        .or_else(|| std::env::var("CEF_PATH").ok())
        .unwrap_or_default();
    let settings = Settings {
        size: std::mem::size_of::<Settings>(),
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
