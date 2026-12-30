// Release builds on Windows are GUI apps: no console window behind the editor.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod acp;
mod agent;
mod app;
mod branding;
mod config;
mod docker;
mod editor;
mod env_vars;
mod file_tree;
mod git;
mod instance;
mod java_project;
mod java_tasks;
mod jdk;
mod lsp;
mod menus;
mod notify;
#[cfg(target_os = "linux")]
mod notify_linux;
mod process;
mod resources;
mod runtime;
mod screenshot;
mod search;
mod shell_env;
mod ssh_hosts;
#[allow(dead_code, clippy::type_complexity, clippy::manual_range_contains)]
mod terminal;
mod theme;
mod tray;
mod ui;
mod update;
mod watch;
mod workspace;

use std::borrow::Cow;
use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::*;

use crate::app::IsengardApp;
use crate::config::{AppConfig, MIN_WINDOW_HEIGHT, MIN_WINDOW_WIDTH};

// Default `Assets` is only ~101 component icons; extras live in the full
// Lucide catalog and must be opted in (not `AllAssets` — ~1 MiB).
gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [
        FilePlus,
        FolderPlus,
        FolderTree,
        Search,
        GitBranch,
        CaseSensitive,
        WholeWord,
        Regex,
        Replace,
        ReplaceAll,
        // Status bar LSP catalog (not in default ~101 set).
        BrainCircuit,
        Circle,
        Download,
        Trash,
        // Agent panel (status bar toggle, header, tool rows, composer).
        Bot,
        PanelRightClose,
        Plus,
        LogIn,
        RotateCw,
        ArrowUp,
        Check,
        CircleX,
        FileText,
        File,
        Folder,
        Image,
        Paperclip,
        Pencil,
        SquareTerminal,
        Brain,
        Globe,
        Wrench,
        MessagesSquare,
        // Composer config taps (Mode / Model / Version / Context / Fast / …).
        // Model uses Cpu (not Bot — Bot is the agent panel / status-bar toggle).
        Shield,
        ShieldQuestionMark,
        Sparkles,
        PencilSparkles, // Improve + Git Suggest trigger (distinct from Mode Auto's Sparkles)
        WandSparkles,   // Git Suggest → Generate (heuristic) menu row
        ListTodo,
        Cpu,
        Tag,
        Maximize2,
        Zap,
        Users,
        SlidersHorizontal,
        Bug,           // Mode Debug (when an agent advertises it)
        Layers,        // Mode Multitask (when an agent advertises it)
        Scissors,      // File tree: row marked as cut (Copy is in the default set)
        Lock,          // Env variables: secret row
        LockOpen,      // Env variables: not a secret
        TriangleAlert, // Services section: restart required
        Container,     // Sidebar strip: Docker view
        Lightbulb,     // Editor: quick-fix bulb + code-action popup (quick fix)
        Code,          // Code-action popup: source actions
        // Screenshot tool (status-bar camera, popover rows, editor toolbar).
        Camera,
        X,         // Cancel the countdown
        Scan,      // Region row
        Monitor,   // Display rows
        AppWindow, // Window rows
        Pen,       // Editor: pen tool
        Crop,      // Editor: crop tool
        Server,    // Sidebar: SSH Hosts strip
        Coffee,    // Sidebar: Java view strip
    ]
);

struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

/// Release Windows builds have no console, so a panic or a failed window open
/// vanishes. Log everything (info+, `RUST_LOG` overrides) and panics to
/// `<local data>\isengard\isengard.log`, truncated each launch.
#[cfg(windows)]
fn init_logging() {
    use std::io::Write;
    let file = dirs::data_local_dir().and_then(|dir| {
        let dir = dir.join("isengard");
        std::fs::create_dir_all(&dir).ok()?;
        std::fs::File::create(dir.join("isengard.log")).ok()
    });
    let Some((file, sink)) = file.and_then(|f| Some((f.try_clone().ok()?, f))) else {
        env_logger::init();
        return;
    };
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .target(env_logger::Target::Pipe(Box::new(sink)))
        .init();
    let panic_file = file;
    std::panic::set_hook(Box::new(move |info| {
        // `&File` implements `Write`; the hook is `Fn`, so no `&mut` capture.
        let mut out = &panic_file;
        let _ = writeln!(
            out,
            "PANIC: {info}\n{}",
            std::backtrace::Backtrace::force_capture()
        );
        let _ = out.flush();
    }));
    log::info!("isengard {} starting", env!("CARGO_PKG_VERSION"));
}

#[cfg(not(windows))]
fn init_logging() {
    env_logger::init();
}

fn main() {
    init_logging();
    // Before any thread starts: set_var is only sound while single-threaded.
    shell_env::import_login_path();
    update::cleanup_old_exe();
    process::prewarm_git_env();
    // `isengard <folder>` opens a folder, `isengard <x.isengard-workspace>` a workspace,
    // and `isengard <file>` opens its parent folder and the file.
    let initial_path = std::env::args_os().nth(1).map(PathBuf::from);
    // Already open in another running window: raise that one instead.
    // A bare launch wakes a process that only lives on in the tray.
    if initial_path
        .as_deref()
        .map_or_else(instance::wake_windowless, instance::forward_to_running)
    {
        return;
    }

    let application = gpui_kit::application()
        .with_assets(AppAssets)
        .with_quit_mode(QuitMode::LastWindowClosed);
    // macOS Dock click: with every window closed (the tray keeps the process
    // alive) open a fresh one, as Finder / Safari do. With windows open the OS
    // already raises them.
    application.on_reopen(|cx| {
        if cx.windows().is_empty()
            && let Some(bar) = cx.try_global::<MainMenuBar>().map(|b| b.0.clone())
        {
            open_main_window(AppConfig::load(), None, bar, cx);
            cx.activate(true);
        }
    });
    application.run(move |cx| {
        gpui_kit::init(cx); // must come before any component is used
        editor::highlights::init();
        branding::set_dock_icon();
        cx.set_app_identity(branding::APP_ID, "Isengard");
        theme::load_fonts(cx);
        let config = AppConfig::load();
        theme::apply(&config, None, cx);
        app::init(cx);
        let app_menu_bar = menus::init(cx);
        cx.set_global(MainMenuBar(app_menu_bar.clone()));
        // Dock right-click → "New Window" (ignored off macOS).
        cx.set_dock_menu(vec![MenuItem::action("New Window", app::NewWindow)]);

        open_main_window(config, initial_path, app_menu_bar.clone(), cx);
        start_tray(app_menu_bar, cx);
        cx.activate(true);
    });
}

/// The menu bar entity every window shares, for opening windows after startup.
struct MainMenuBar(Entity<gpui_kit::component::menu::AppMenuBar>);

impl Global for MainMenuBar {}

/// This process has no window and lives on in the tray: registered so a later
/// launch wakes it (see `instance::wake_windowless`). Held while parked.
struct Parked(
    #[allow(dead_code)] instance::Registration,
    #[allow(dead_code)] Task<()>,
);

impl Global for Parked {}

/// Registers the windowless process and opens a window when a launch asks.
// ponytail: a cancelled park (a window opened another way) leaves its listener
// thread blocked on accept for the rest of the process; one thread per
// close-all cycle. Upgrade = a shutdown flag the listener checks.
fn park(app_menu_bar: Entity<gpui_kit::component::menu::AppMenuBar>, cx: &mut App) {
    if cx.has_global::<Parked>() || !cx.windows().is_empty() {
        return;
    }
    // No window, so no sampler to do this later.
    app::trim_heap_soon(cx);
    let Some((registration, requests)) = instance::Registration::start_windowless() else {
        return;
    };
    let task = cx.spawn(async move |cx| {
        if requests.recv_async().await.is_ok() {
            cx.update(|cx| {
                open_main_window(AppConfig::load(), None, app_menu_bar, cx);
                cx.activate(true);
            });
        }
    });
    cx.set_global(Parked(registration, task));
}

/// Opens an editor window sized / placed from the saved config.
fn open_main_window(
    config: AppConfig,
    initial_path: Option<PathBuf>,
    app_menu_bar: Entity<gpui_kit::component::menu::AppMenuBar>,
    cx: &mut App,
) {
    // Dropping it also cancels its pending wake-up task.
    if cx.has_global::<Parked>() {
        cx.remove_global::<Parked>();
    }
    let (w, h) = config.window_size();
    let window_size = size(px(w), px(h));
    let restore_bounds = match (config.window_x, config.window_y) {
        (Some(x), Some(y)) => Bounds {
            origin: point(px(x), px(y)),
            size: window_size,
        },
        _ => Bounds::centered(None, window_size, cx),
    };
    let window_bounds = if config.window_maximized {
        WindowBounds::Maximized(restore_bounds)
    } else {
        WindowBounds::Windowed(restore_bounds)
    };
    let options = WindowOptions {
        window_bounds: Some(window_bounds),
        window_min_size: Some(size(px(MIN_WINDOW_WIDTH), px(MIN_WINDOW_HEIGHT))),
        // app_id: Wayland `.desktop` match. icon: X11 `_NET_WM_ICON`
        // (ignored elsewhere; Windows uses .exe embed, macOS Dock API).
        app_id: Some(branding::APP_ID.into()),
        icon: branding::window_icon(),
        // The OS's own title bar on every platform (traffic lights, caption
        // buttons, the desktop's header bar). Where a Wayland compositor has
        // no server-side decorations (GNOME) GPUI falls back to client-side
        // and the app draws a title bar itself (`render_title_bar`).
        titlebar: Some(TitlebarOptions {
            title: Some("Isengard".into()),
            appears_transparent: false,
            traffic_light_position: None,
        }),
        window_decorations: Some(WindowDecorations::Server),
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, |window, cx| {
        window.set_window_title("Isengard");
        cx.new(|cx| IsengardApp::new(config, initial_path, app_menu_bar, window, cx))
    })
    .expect("failed to open window");
    log::info!("window opened");
}

/// Shows the tray icon and acts on its menu. The tray belongs to the process,
/// not a window: closing the last window leaves it running so the tray tools
/// (screenshot) stay available; a pick with no window opens a fresh one, and
/// Quit exits. Without a tray the app quits with its last window. With no window
/// of its own, a pick goes to the window process focused last (`forward_tray`).
///
/// Only one running Isengard shows the icon (`tray::claim`); the others keep
/// checking, so when the owner quits another one takes the icon over.
fn start_tray(app_menu_bar: Entity<gpui_kit::component::menu::AppMenuBar>, cx: &mut App) {
    if cfg!(test) {
        return;
    }
    cx.spawn(async move |cx| {
        let (_lock, _tray, commands) = loop {
            if let Some(lock) = tray::claim() {
                match tray::start() {
                    Some((tray, commands)) => break (lock, tray, commands),
                    None => return, // no tray on this desktop; don't retry
                }
            }
            cx.background_executor().timer(Duration::from_secs(5)).await;
        };
        cx.update(|cx| {
            cx.set_quit_mode(QuitMode::Explicit);
            // The process outlives its last window from here on: register it
            // so a launch wakes it instead of starting a second process.
            let bar = cx.global::<MainMenuBar>().0.clone();
            cx.on_window_closed(move |cx, _| park(bar.clone(), cx))
                .detach();
        });
        while let Ok(pick) = commands.recv_async().await {
            cx.update(|cx| {
                let command = pick.command;
                if app::run_tray_command_on_active(&pick, cx) {
                    return;
                }
                // No window left: Quit just exits.
                if command == tray::Command::Quit {
                    cx.quit();
                    return;
                }
                let app_menu_bar = app_menu_bar.clone();
                cx.spawn(async move |cx| {
                    // Another process may still have a window: the one focused
                    // last takes the pick instead of this process opening one.
                    let wanted = matches!(
                        command,
                        tray::Command::Screenshot
                            | tray::Command::Show
                            | tray::Command::CheckForUpdates
                    );
                    if wanted {
                        let forwarded = {
                            let pick = pick.clone();
                            cx.background_spawn(async move { instance::forward_tray(&pick) })
                                .await
                        };
                        if forwarded {
                            return;
                        }
                    }
                    cx.update(|cx| {
                        // Nothing answered: a screenshot captures first (a
                        // window must not cover it), anything else opens one.
                        if command == tray::Command::Screenshot {
                            screenshot_without_window(pick.token, app_menu_bar, cx);
                            return;
                        }
                        open_main_window(AppConfig::load(), None, app_menu_bar, cx);
                        // With no window left, "New Window" is just this window.
                        if command != tray::Command::NewWindow {
                            app::run_tray_command_on_active(&pick, cx);
                        }
                    });
                })
                .detach();
            });
        }
    })
    .detach();
}

/// Tray "Take Screenshot" with no window: capture first, so a window never
/// covers what the user wants to grab; the window opens once there is a shot
/// to edit. Esc / failure leave no window behind.
fn screenshot_without_window(
    token: Option<String>,
    app_menu_bar: Entity<gpui_kit::component::menu::AppMenuBar>,
    cx: &mut App,
) {
    cx.spawn(async move |cx| {
        let captured = cx
            .background_spawn(async { screenshot::capture_region() })
            .await;
        cx.update(|cx| match captured {
            Ok(Some(img)) => {
                open_main_window(AppConfig::load(), None, app_menu_bar, cx);
                cx.activate(true);
                app::open_screenshot_on_active(img, token.as_deref(), cx);
                // Still unfocused (no token / refused): fall back to a notification.
                app::screenshot_ready_alert(cx);
            }
            Ok(None) => log::info!("screenshot: cancelled"),
            Err(err) => log::warn!("screenshot: failed: {err:#}"),
        });
    })
    .detach();
}

#[cfg(test)]
mod asset_tests {
    use super::AppAssets;
    use gpui_kit::AssetSource as _;

    #[test]
    fn code_action_popup_icons_are_embedded() {
        for name in [
            "lightbulb",
            "wrench",
            "code",
            "sparkles",
            "camera",
            "x",
            "scan",
            "monitor",
            "app-window",
            "pen",
            "crop",
            "server",
            "coffee",
        ] {
            let path = format!("icons/{name}.svg");
            assert!(
                AppAssets.load(&path).unwrap().is_some(),
                "{path} missing from AppAssets (add it to icon_assets! in main.rs)"
            );
        }
    }
}
