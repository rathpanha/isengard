//! Connection to the shared browser host: find / start it, send commands,
//! turn its frame notices into images.
use browser_proto::{Command, Event};
use gpui_kit::RenderImage;
use std::sync::Arc;

/// What the connection thread reports to the view.
pub enum Msg {
    /// The write half, once the host is reachable.
    Connected(Arc<Conn>),
    Event(Event),
    /// A new page image (already copied out of the shared frame file).
    Frame(Arc<RenderImage>),
    /// A new DevTools image, read the same way.
    DevToolsFrame(Arc<RenderImage>),
    /// No host could be reached; the text says why.
    Unavailable(String),
    Disconnected,
}

#[cfg(unix)]
pub use unix::{Conn, connect};

#[cfg(unix)]
mod unix {
    use super::*;
    use browser_proto::encode;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    /// Write half of the connection; cheap to share with the paint path.
    pub struct Conn {
        writer: Mutex<UnixStream>,
    }

    impl Conn {
        pub fn send(&self, cmd: &Command) {
            let _ = self
                .writer
                .lock()
                .unwrap()
                .write_all(encode(cmd).as_bytes());
        }
    }

    /// `ISENGARD_BROWSER_HOST`, else beside this executable, else (dev
    /// builds) the host's own `target/` dir in the source tree.
    fn host_binary() -> Option<PathBuf> {
        let name = "isengard-browser";
        if let Some(p) = std::env::var_os("ISENGARD_BROWSER_HOST") {
            return Some(PathBuf::from(p));
        }
        let beside = std::env::current_exe().ok()?.parent()?.join(name);
        if beside.exists() {
            return Some(beside);
        }
        if cfg!(debug_assertions) {
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("browser-host/target");
            return ["debug", "release"]
                .iter()
                .map(|d| root.join(d).join(name))
                .find(|p| p.exists());
        }
        None
    }

    fn spawn_host() -> Result<(), String> {
        let bin = host_binary().ok_or_else(|| {
            "Browser engine not installed (isengard-browser not found)".to_string()
        })?;
        let mut cmd = crate::process::command(&bin);
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        {
            // Its own process group: the host outlives the window that started it.
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        cmd.spawn()
            .map(|_| ())
            .map_err(|e| format!("Could not start the browser engine: {e}"))
    }

    fn open() -> Result<UnixStream, String> {
        let path = browser_proto::socket_path();
        if let Ok(s) = UnixStream::connect(&path) {
            return Ok(s);
        }
        spawn_host()?;
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(150));
            if let Ok(s) = UnixStream::connect(&path) {
                return Ok(s);
            }
        }
        Err("The browser engine did not start".into())
    }

    /// Connect on a background thread; everything arrives on `tx`.
    pub fn connect(tx: flume::Sender<Msg>) {
        std::thread::spawn(move || {
            let stream = match open() {
                Ok(s) => s,
                Err(why) => {
                    let _ = tx.send(Msg::Unavailable(why));
                    return;
                }
            };
            let Ok(writer) = stream.try_clone() else {
                let _ = tx.send(Msg::Unavailable(
                    "Could not reach the browser engine".into(),
                ));
                return;
            };
            let _ = tx.send(Msg::Connected(Arc::new(Conn {
                writer: Mutex::new(writer),
            })));
            let mut frames = FrameFile::new(browser_proto::frame_path());
            let mut tools = FrameFile::new(browser_proto::devtools_frame_path());
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                let Some(event) = browser_proto::decode::<Event>(&line) else {
                    continue;
                };
                let msg = match event {
                    Event::Frame { .. } => match frames.read() {
                        Some(img) => Msg::Frame(img),
                        None => continue,
                    },
                    Event::DevToolsFrame { .. } => match tools.read() {
                        Some(img) => Msg::DevToolsFrame(img),
                        None => continue,
                    },
                    other => Msg::Event(other),
                };
                if tx.send(msg).is_err() {
                    return;
                }
            }
            let _ = tx.send(Msg::Disconnected);
        });
    }

    /// Read-only mapping of one of the host's frame files.
    struct FrameFile {
        path: PathBuf,
        map: Option<memmap2::Mmap>,
    }

    impl FrameFile {
        fn new(path: PathBuf) -> Self {
            Self { path, map: None }
        }

        fn read(&mut self) -> Option<Arc<RenderImage>> {
            if self.map.is_none() {
                let file = std::fs::File::open(&self.path).ok()?;
                // SAFETY: the host only rewrites pixels in place; a torn read
                // shows as one odd frame, never as memory unsafety.
                self.map = unsafe { memmap2::Mmap::map(&file) }.ok();
            }
            let map = self.map.as_ref()?;
            for _ in 0..2 {
                let (before, w, h) = browser_proto::frame::read_header(map)?;
                let bytes = w as usize * h as usize * 4;
                let pixels = map[browser_proto::frame::HEADER..][..bytes].to_vec();
                if browser_proto::frame::read_header(map).map(|f| f.0) == Some(before) {
                    // CEF frames are BGRA, which is what GPUI's image buffer holds.
                    let buf = image::RgbaImage::from_raw(w, h, pixels)?;
                    return Some(Arc::new(RenderImage::new([image::Frame::new(buf)])));
                }
            }
            None
        }
    }
}

#[cfg(not(unix))]
pub use other::{Conn, connect};

/// Windows has no host yet (the host speaks Unix sockets).
#[cfg(not(unix))]
mod other {
    use super::*;

    pub struct Conn;

    impl Conn {
        pub fn send(&self, _cmd: &Command) {}
    }

    pub fn connect(tx: flume::Sender<Msg>) {
        let _ = tx.send(Msg::Unavailable(
            "The Browser is not available on this platform yet".into(),
        ));
    }
}
