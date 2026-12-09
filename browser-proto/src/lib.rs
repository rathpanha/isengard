//! Wire protocol between Isengard windows (clients) and the one shared
//! browser host process. Line-delimited JSON over a local socket; pixels
//! travel through a memory-mapped frame file (see [`frame`]).
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Mouse buttons as sent over the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Button {
    Left,
    Middle,
    Right,
}

/// Client → host.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Command {
    /// Open a tab (blank when `url` is `None`) and switch to it.
    NewTab { url: Option<String> },
    CloseTab { id: u32 },
    SelectTab { id: u32 },
    /// Pinned tabs stay first, keep their address across restarts and have no close button.
    PinTab { id: u32, pinned: bool },
    /// The remaining commands act on the active tab.
    Navigate { url: String },
    Back,
    Forward,
    Reload,
    /// The sender now owns the view size (it is the focused window).
    Resize { width: u32, height: u32 },
    MouseMove { x: i32, y: i32 },
    MouseButton { x: i32, y: i32, button: Button, down: bool, clicks: i32 },
    Wheel { x: i32, y: i32, dx: i32, dy: i32 },
    /// `text` is the typed character(s); `code` is a Windows virtual key code.
    Key { code: i32, text: Option<String>, down: bool, mods: u32 },
    Focus { focused: bool },
    /// Download `url` to `path` (the window already asked the user).
    Save { url: String, path: String },
    /// Fetch an image with the browser's session; answered by `Event::CopyImage`.
    CopyImage { url: String },
    /// Edit commands for the focused frame of the active tab.
    Edit { op: EditOp },
    /// Ask what was blocked; answered by `Event::BlockedList`.
    BlockedList,
    /// Open (or close) DevTools for the active tab.
    DevTools { open: bool },
    /// Show pages as a phone would (mobile user agent, touch, viewport meta tag).
    Mobile { on: bool },
    /// The DevTools pane's size.
    DevToolsResize { width: u32, height: u32 },
    /// Mouse, wheel, key or focus input for the DevTools pane.
    DevToolsInput { cmd: Box<Command> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EditOp {
    Cut,
    Copy,
    Paste,
    SelectAll,
}

/// The mouse cursor the page asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CursorKind {
    #[default]
    Arrow,
    Hand,
    Text,
    Cross,
    ResizeH,
    ResizeV,
    ResizeNesw,
    ResizeNwse,
    Move,
    NotAllowed,
    Grab,
    Grabbing,
    Wait,
}

/// What a context-menu entry does when picked (run by the window).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MenuAction {
    Back,
    Forward,
    Reload,
    OpenInNewTab { url: String },
    CopyText { text: String },
    CopyImage { url: String },
    /// Ask where to save, then `Command::Save`.
    SaveAs { url: String },
    Edit { op: EditOp },
    /// Open DevTools for the page.
    Inspect,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MenuEntry {
    Separator,
    Item { label: String, action: MenuAction, enabled: bool },
}

/// Modifier bits carried in [`Command::Key::mods`] (CEF `EVENTFLAG_*` values).
pub mod mods {
    pub const SHIFT: u32 = 1 << 1;
    pub const CTRL: u32 = 1 << 2;
    pub const ALT: u32 = 1 << 3;
}

/// Host → client.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Event {
    /// A new frame is in the frame file (`seq` is the frame counter).
    Frame { seq: u64, width: u32, height: u32 },
    /// The open tabs, in order, and which one is active.
    Tabs { tabs: Vec<TabInfo>, active: u32 },
    /// Requests the host blocked since it started.
    Blocked { count: u64 },
    /// Sent only to the window that asked: blocked requests per host, most first.
    BlockedList { entries: Vec<BlockedEntry> },
    Cursor { kind: CursorKind },
    /// Sent only to the window that right-clicked.
    ContextMenu { entries: Vec<MenuEntry> },
    /// Sent only to the window that asked: a PNG of the image to put on the clipboard.
    CopyImage { path: String },
    /// A download finished (to the window that started it).
    Saved { path: String },
    /// DevTools opened or closed for the active tab.
    DevTools { open: bool },
    /// Mobile view switched on or off.
    Mobile { on: bool },
    /// A new DevTools frame is in the DevTools frame file (same layout as [`frame`]).
    DevToolsFrame { seq: u64, width: u32, height: u32 },
}

/// How many requests to one host were blocked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockedEntry {
    pub host: String,
    pub count: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabInfo {
    pub id: u32,
    pub url: String,
    pub title: String,
    pub can_back: bool,
    pub can_forward: bool,
    pub loading: bool,
    #[serde(default)]
    pub pinned: bool,
    /// PNG of the page's icon on disk (under [`favicon_dir`]); empty when it has none.
    #[serde(default)]
    pub favicon: String,
}

pub fn encode<T: Serialize>(msg: &T) -> String {
    let mut line = serde_json::to_string(msg).expect("protocol messages serialize");
    line.push('\n');
    line
}

pub fn decode<'a, T: Deserialize<'a>>(line: &'a str) -> Option<T> {
    serde_json::from_str(line.trim_end()).ok()
}

/// `<data dir>/isengard/browser` — profile, filters, socket, frame file.
pub fn data_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("isengard")
        .join("browser")
}

/// Page icons the host downloaded, one PNG per icon address.
pub fn favicon_dir() -> PathBuf {
    data_dir().join("favicons")
}

/// Unix socket the host listens on (loopback TCP port file on Windows is a
/// later step — the host is Linux-verified only).
pub fn pinned_path() -> PathBuf {
    data_dir().join("pinned.json")
}

pub fn socket_path() -> PathBuf {
    data_dir().join("host.sock")
}

pub fn frame_path() -> PathBuf {
    data_dir().join("frame.bgra")
}

pub fn devtools_frame_path() -> PathBuf {
    data_dir().join("devtools.bgra")
}

/// Frame file layout: a fixed header followed by BGRA pixels.
///
/// ```text
/// 0  u64 seq   (written last — readers retry when it changes mid-read)
/// 8  u32 width
/// 12 u32 height
/// 16 pixels, width*height*4 bytes
/// ```
pub mod frame {
    pub const HEADER: usize = 16;
    /// Largest frame the file is sized for (4K).
    pub const MAX_BYTES: usize = HEADER + 3840 * 2160 * 4;

    pub fn write_header(buf: &mut [u8], seq: u64, width: u32, height: u32) {
        buf[8..12].copy_from_slice(&width.to_le_bytes());
        buf[12..16].copy_from_slice(&height.to_le_bytes());
        buf[0..8].copy_from_slice(&seq.to_le_bytes());
    }

    /// `(seq, width, height)` if the buffer holds a complete frame.
    pub fn read_header(buf: &[u8]) -> Option<(u64, u32, u32)> {
        if buf.len() < HEADER {
            return None;
        }
        let seq = u64::from_le_bytes(buf[0..8].try_into().ok()?);
        let width = u32::from_le_bytes(buf[8..12].try_into().ok()?);
        let height = u32::from_le_bytes(buf[12..16].try_into().ok()?);
        let need = HEADER + width as usize * height as usize * 4;
        (width > 0 && height > 0 && buf.len() >= need).then_some((seq, width, height))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_round_trip() {
        let cmd = Command::Navigate { url: "https://example.com".into() };
        assert_eq!(decode::<Command>(&encode(&cmd)), Some(cmd));
        let cmd = Command::NewTab { url: None };
        assert_eq!(decode::<Command>(&encode(&cmd)), Some(cmd));
        let ev = Event::Tabs {
            tabs: vec![TabInfo {
                id: 2,
                url: "https://a.b".into(),
                title: "t".into(),
                can_back: true,
                can_forward: false,
                loading: true,
                pinned: true,
                favicon: "/tmp/a.png".into(),
            }],
            active: 2,
        };
        assert_eq!(decode::<Event>(&encode(&ev)), Some(ev));
        let menu = Event::ContextMenu {
            entries: vec![
                MenuEntry::Item {
                    label: "Copy link address".into(),
                    action: MenuAction::CopyText { text: "https://a.b".into() },
                    enabled: true,
                },
                MenuEntry::Separator,
            ],
        };
        assert_eq!(decode::<Event>(&encode(&menu)), Some(menu));
        let list = Event::BlockedList {
            entries: vec![BlockedEntry { host: "ads.example".into(), count: 3 }],
        };
        assert_eq!(decode::<Event>(&encode(&list)), Some(list));
        let tools = Command::DevToolsInput { cmd: Box::new(Command::MouseMove { x: 1, y: 2 }) };
        assert_eq!(decode::<Command>(&encode(&tools)), Some(tools));
        let mobile = Command::Mobile { on: true };
        assert_eq!(decode::<Command>(&encode(&mobile)), Some(mobile));
        let open = Command::DevTools { open: true };
        assert_eq!(decode::<Command>(&encode(&open)), Some(open));
        let ask = Command::BlockedList;
        assert_eq!(decode::<Command>(&encode(&ask)), Some(ask));
        let cursor = Event::Cursor { kind: CursorKind::Hand };
        assert_eq!(decode::<Event>(&encode(&cursor)), Some(cursor));
        assert_eq!(decode::<Event>("garbage"), None);
    }

    #[test]
    fn frame_header_round_trip() {
        let mut buf = vec![0u8; frame::HEADER + 2 * 2 * 4];
        assert_eq!(frame::read_header(&buf), None);
        frame::write_header(&mut buf, 7, 2, 2);
        assert_eq!(frame::read_header(&buf), Some((7, 2, 2)));
        assert_eq!(frame::read_header(&buf[..20]), None);
    }
}
