//! System tray icon with quick actions. Menu picks arrive as [`Command`]s on a
//! channel; `app/tray.rs` turns them into app behaviour.
//!
//! macOS / Windows use `tray-icon` (must be created on the main thread, which
//! GPUI's `run` closure is). Linux uses `ksni` (StatusNotifierItem over
//! D-Bus). Stock GNOME shows no tray icons without the AppIndicator
//! extension; `start` still succeeds when a watcher exists and returns `None`
//! (logged) when none does.
// ponytail: static menu; upgrade = an "Open recent" submenu rebuilt when the
// recent folders change.

use image::imageops::{self, FilterType};

/// Something the user picked from the tray.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// Region screenshot (the OS's own selection UI).
    Screenshot,
    /// Bring the window to the front (left click on the icon, where supported).
    Show,
    /// Another process with its own window (the tray stands in for the Dock menu).
    NewWindow,
    OpenFolder,
    CheckForUpdates,
    Quit,
}

impl Command {
    /// Stable name, for menu ids and for forwarding a pick between processes.
    pub const fn name(self) -> &'static str {
        match self {
            Command::Screenshot => "screenshot",
            Command::Show => "show",
            Command::NewWindow => "new-window",
            Command::OpenFolder => "open-folder",
            Command::CheckForUpdates => "check-updates",
            Command::Quit => "quit",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        [
            Command::Screenshot,
            Command::Show,
            Command::NewWindow,
            Command::OpenFolder,
            Command::CheckForUpdates,
            Command::Quit,
        ]
        .into_iter()
        .find(|c| c.name() == name)
    }
}

/// A tray pick plus the compositor's activation token for the click (Wayland
/// only gets a window to the front with one; `None` where there is no such thing).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pick {
    pub command: Command,
    pub token: Option<String>,
}

impl From<Command> for Pick {
    fn from(command: Command) -> Self {
        Pick {
            command,
            token: None,
        }
    }
}

/// Menu entries in display order: (command, label). Quit is added last, after
/// a separator, by each backend.
const ITEMS: [(Command, &str); 5] = [
    (Command::Screenshot, "Take Screenshot"),
    (Command::Show, "Show Isengard"),
    (Command::NewWindow, "New Window"),
    (Command::OpenFolder, "Open Folder…"),
    (Command::CheckForUpdates, "Check for Updates…"),
];

/// The logo as RGBA at `px` × `px`.
fn icon_rgba(px: u32) -> Option<image::RgbaImage> {
    let img = image::load_from_memory(include_bytes!("../assets/logo/logo-512.png")).ok()?;
    Some(imageops::resize(
        &img.to_rgba8(),
        px,
        px,
        FilterType::Lanczos3,
    ))
}

/// Keeps the tray icon alive; dropping it removes the icon.
pub struct Tray {
    _inner: backend::Inner,
}

/// Claims the one tray icon shared by every running Isengard. The OS drops the
/// lock when the process dies, so a crash never leaves it stuck. Keep the file
/// alive for as long as the icon is shown.
pub fn claim() -> Option<std::fs::File> {
    let dir = dirs::data_dir()?.join("isengard");
    std::fs::create_dir_all(&dir).ok()?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(dir.join("tray.lock"))
        .ok()?;
    file.try_lock().ok()?;
    Some(file)
}

/// Shows the tray icon. `None` when the platform has no tray to show it in.
pub fn start() -> Option<(Tray, flume::Receiver<Pick>)> {
    let (tx, rx) = flume::unbounded();
    match backend::start(tx) {
        Ok(inner) => Some((Tray { _inner: inner }, rx)),
        Err(err) => {
            log::warn!("system tray unavailable: {err}");
            None
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
mod backend {
    use super::*;
    use anyhow::{Context, Result, anyhow};
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

    pub type Inner = TrayIcon;

    const QUIT_ID: &str = Command::Quit.name();

    pub fn start(tx: flume::Sender<Pick>) -> Result<Inner> {
        let menu = Menu::new();
        for (cmd, label) in ITEMS {
            menu.append(&MenuItem::with_id(id_of(cmd), label, true, None))?;
        }
        menu.append(&PredefinedMenuItem::separator())?;
        menu.append(&MenuItem::with_id(QUIT_ID, "Quit Isengard", true, None))?;

        let menu_tx = tx.clone();
        MenuEvent::set_event_handler(Some(move |ev: MenuEvent| {
            let id = ev.id.0.as_str();
            let cmd = if id == QUIT_ID {
                Some(Command::Quit)
            } else {
                ITEMS.iter().find(|(c, _)| id_of(*c) == id).map(|(c, _)| *c)
            };
            if let Some(cmd) = cmd {
                _ = menu_tx.send(cmd.into());
            }
        }));

        let img = icon_rgba(64).context("logo failed to decode")?;
        let icon = Icon::from_rgba(img.into_raw(), 64, 64).map_err(|e| anyhow!("{e}"))?;
        let builder = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_icon(icon)
            .with_tooltip("Isengard");

        // Windows convention: left click shows the app, right click the menu.
        // (macOS keeps the menu on left click.)
        #[cfg(target_os = "windows")]
        let builder = {
            use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};
            TrayIconEvent::set_event_handler(Some(move |ev: TrayIconEvent| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = ev
                {
                    _ = tx.send(Command::Show.into());
                }
            }));
            builder.with_menu_on_left_click(false)
        };
        #[cfg(not(target_os = "windows"))]
        drop(tx);

        Ok(builder.build()?)
    }

    fn id_of(cmd: Command) -> &'static str {
        cmd.name()
    }
}

#[cfg(target_os = "linux")]
mod backend {
    use super::*;
    use anyhow::Result;
    use ksni::blocking::{Handle, TrayMethods};
    use ksni::menu::{MenuItem, StandardItem};

    pub type Inner = Handle<LinuxTray>;

    pub struct LinuxTray {
        tx: flume::Sender<Pick>,
        icon: Vec<ksni::Icon>,
    }

    impl ksni::Tray for LinuxTray {
        fn id(&self) -> String {
            crate::branding::APP_ID.into()
        }
        fn title(&self) -> String {
            "Isengard".into()
        }
        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            self.icon.clone()
        }
        fn activate(&mut self, _x: i32, _y: i32) {
            _ = self.tx.send(pick(Command::Show));
        }
        fn menu(&self) -> Vec<MenuItem<Self>> {
            let item = |label: &str, cmd: Command| -> MenuItem<Self> {
                StandardItem {
                    label: label.into(),
                    activate: Box::new(move |this: &mut Self| _ = this.tx.send(pick(cmd))),
                    ..Default::default()
                }
                .into()
            };
            let mut menu: Vec<_> = ITEMS.iter().map(|(cmd, label)| item(label, *cmd)).collect();
            menu.push(MenuItem::Separator);
            menu.push(item("Quit Isengard", Command::Quit));
            menu
        }
    }

    /// The click's activation token. The shell hands it over around the click
    /// (KDE can be a moment late), so look for it briefly.
    fn pick(command: Command) -> Pick {
        let token = (0..50).find_map(|_| {
            ksni::current_xdg_activation_token().or_else(|| {
                std::thread::sleep(std::time::Duration::from_millis(1));
                None
            })
        });
        log::info!("tray: {command:?} (activation token: {})", token.is_some());
        Pick { command, token }
    }

    pub fn start(tx: flume::Sender<Pick>) -> Result<Inner> {
        // StatusNotifierItem wants ARGB32 in network byte order.
        let icon = icon_rgba(64)
            .map(|img| {
                let data = img
                    .pixels()
                    .flat_map(|p| [p[3], p[0], p[1], p[2]])
                    .collect();
                vec![ksni::Icon {
                    width: 64,
                    height: 64,
                    data,
                }]
            })
            .unwrap_or_default();
        Ok(LinuxTray { tx, icon }.spawn()?)
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
mod backend {
    pub type Inner = ();
    pub fn start(_: flume::Sender<super::Pick>) -> anyhow::Result<Inner> {
        Err(anyhow::anyhow!("not supported on this platform"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logo_decodes_for_the_tray_icon() {
        let img = icon_rgba(64).expect("logo decodes");
        assert_eq!((img.width(), img.height()), (64, 64));
        assert!(img.pixels().any(|p| p[3] > 0));
    }
}
