// Release builds on Windows are GUI apps: no console window behind the editor.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod acp;
mod agent;
mod app;
mod branding;
mod config;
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

use gpui_kit::component::TitleBar;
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
        TriangleAlert, // Services menu: restart required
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
    if initial_path
        .as_deref()
        .is_some_and(instance::forward_to_running)
    {
        return;
    }

    gpui_kit::application()
        .with_assets(AppAssets)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx| {
            gpui_kit::init(cx); // must come before any component is used
            editor::highlights::init();
            branding::set_dock_icon();
            cx.set_app_identity(branding::APP_ID, "Isengard");
            theme::load_fonts(cx);
            let config = AppConfig::load();
            theme::apply(&config, None, cx);
            app::init(cx);
            let app_menu_bar = menus::init(cx);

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
                ..TitleBar::window_options()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                window.set_window_title("Isengard");
                cx.new(|cx| IsengardApp::new(config, initial_path, app_menu_bar, window, cx))
            })
            .expect("failed to open window");
            log::info!("window opened");
            cx.activate(true);
        });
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
        ] {
            let path = format!("icons/{name}.svg");
            assert!(
                AppAssets.load(&path).unwrap().is_some(),
                "{path} missing from AppAssets (add it to icon_assets! in main.rs)"
            );
        }
    }
}
