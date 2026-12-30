//! One window per folder/workspace across processes. Each running Isengard
//! registers the folders/workspace file it has open in
//! `<data dir>/isengard/instances/<pid>` (line 1: loopback port, then one key
//! per line) and listens on that port. A launch with a path first asks the
//! instance that already has it open to come to the front, and exits if one
//! answers; otherwise it starts normally. A process that outlives its last
//! window (kept alive by the tray) registers `<pid>.windowless` with the
//! [`WINDOWLESS`] key instead, so a launch with no path wakes it rather than
//! starting a second process. The process that owns the tray icon, when it has
//! no window, hands a tray pick to the window process that was focused last
//! ([`forward_tray`]); each window touches its entry when it gains focus.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::tray::{Command, Pick};
use crate::workspace::Workspace;

/// Sent to the running app by another process.
pub enum Request {
    /// Another launch asked for what this process has open.
    Raise {
        /// A file passed on the command line, to open once the window is up.
        file: Option<PathBuf>,
    },
    /// A tray pick the tray's owner had no window for.
    Tray(Pick),
}

fn registry_dir() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("isengard").join("instances"))
}

fn key_of(path: &Path) -> String {
    fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

/// What a command-line path claims: the workspace file, the folder, or a
/// file's parent folder (plus the file to open).
fn launch_key(arg: &Path) -> Option<(String, Option<PathBuf>)> {
    if Workspace::is_workspace_file(arg) || arg.is_dir() {
        return Some((key_of(arg), None));
    }
    if arg.is_file() {
        let parent = arg.parent().filter(|p| !p.as_os_str().is_empty())?;
        return Some((key_of(parent), Some(fs::canonicalize(arg).ok()?)));
    }
    None
}

/// Key of a process with no window open. Real keys are absolute paths, so it
/// cannot collide with one.
const WINDOWLESS: &str = "windowless";

/// Asks a running instance that has `arg` open to raise its window. `true`
/// means one did, so this process should exit instead of opening a second
/// window. Stale registry entries (crashed instance) are removed.
pub fn forward_to_running(arg: &Path) -> bool {
    let Some((key, file)) = launch_key(arg) else {
        return false;
    };
    forward_key(&key, file.as_deref())
}

/// A launch with no path: wakes a process that is only alive in the tray (no
/// window) so it opens one, instead of starting a second process.
pub fn wake_windowless() -> bool {
    forward_key(WINDOWLESS, None)
}

fn forward_key(key: &str, file: Option<&Path>) -> bool {
    let Some(dir) = registry_dir() else {
        return false;
    };
    let Ok(entries) = fs::read_dir(&dir) else {
        return false;
    };
    let own = std::process::id().to_string();
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy() == own {
            continue;
        }
        let Ok(text) = fs::read_to_string(entry.path()) else {
            continue;
        };
        let mut lines = text.lines();
        let Some(port) = lines.next().and_then(|l| l.parse::<u16>().ok()) else {
            continue;
        };
        if !lines.any(|l| l == key) {
            continue;
        }
        match ask_raise(port, file) {
            true => return true,
            false => {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    false
}

/// Hands a tray pick to the window process that was focused last. `true`
/// means one took it. Our own entry and windowless processes are skipped.
pub fn forward_tray(pick: &Pick) -> bool {
    let Some(dir) = registry_dir() else {
        return false;
    };
    let Ok(entries) = fs::read_dir(&dir) else {
        return false;
    };
    let own = std::process::id().to_string();
    let mut windows: Vec<_> = entries
        .flatten()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name != own && !name.ends_with(".windowless")
        })
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    windows.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
    let line = format!(
        "tray\t{}\t{}",
        pick.command.name(),
        pick.token.as_deref().unwrap_or_default()
    );
    for (_, path) in windows {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Some(port) = text.lines().next().and_then(|l| l.parse::<u16>().ok()) else {
            continue;
        };
        if ask(port, &line) {
            return true;
        }
        let _ = fs::remove_file(&path);
    }
    false
}

fn ask_raise(port: u16, file: Option<&Path>) -> bool {
    let file = file.map(|f| f.to_string_lossy().into_owned());
    ask(port, &format!("raise\t{}", file.unwrap_or_default()))
}

fn ask(port: u16, line: &str) -> bool {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(300)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(1500)));
    if writeln!(stream, "{line}").is_err() {
        return false;
    }
    let mut reply = [0u8; 2];
    stream.read_exact(&mut reply).is_ok() && &reply == b"ok"
}

fn parse_request(line: &str) -> Option<Request> {
    if let Some(rest) = line.strip_prefix("raise\t") {
        let file = (!rest.is_empty()).then(|| PathBuf::from(rest));
        return Some(Request::Raise { file });
    }
    let (name, token) = line.strip_prefix("tray\t")?.split_once('\t')?;
    Some(Request::Tray(Pick {
        command: Command::from_name(name)?,
        token: (!token.is_empty()).then(|| token.to_owned()),
    }))
}

/// This process's entry in the registry. Dropping removes it.
pub struct Registration {
    path: PathBuf,
    port: u16,
}

impl Registration {
    /// Starts listening; requests arrive on the returned receiver.
    pub fn start() -> Option<(Self, flume::Receiver<Request>)> {
        Self::start_as(std::process::id().to_string())
    }

    /// A process with no window left. Its own file name, so it never clashes
    /// with a window's entry while one closes and the other drops.
    pub fn start_windowless() -> Option<(Self, flume::Receiver<Request>)> {
        let (this, rx) = Self::start_as(format!("{}.windowless", std::process::id()))?;
        let _ = fs::write(&this.path, format!("{}\n{WINDOWLESS}\n", this.port));
        Some((this, rx))
    }

    fn start_as(name: String) -> Option<(Self, flume::Receiver<Request>)> {
        let dir = registry_dir()?;
        fs::create_dir_all(&dir).ok()?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).ok()?;
        let port = listener.local_addr().ok()?.port();
        let (tx, rx) = flume::unbounded();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let mut line = String::new();
                if BufReader::new(&stream).read_line(&mut line).is_err() {
                    continue;
                }
                let Some(request) = parse_request(line.trim_end_matches(['\r', '\n'])) else {
                    continue;
                };
                if tx.send(request).is_err() {
                    break;
                }
                let _ = (&stream).write_all(b"ok");
            }
        });
        let this = Self {
            path: dir.join(name),
            port,
        };
        this.set_workspace(None);
        Some((this, rx))
    }

    /// Marks this window as the one focused last (newest entry wins in
    /// [`forward_tray`]).
    pub fn touch(&self) {
        if let Ok(file) = fs::OpenOptions::new().write(true).open(&self.path) {
            let _ = file.set_modified(std::time::SystemTime::now());
        }
    }

    /// Publishes what this window has open (nothing on the welcome screen).
    pub fn set_workspace(&self, workspace: Option<&Workspace>) {
        let mut text = format!("{}\n", self.port);
        if let Some(ws) = workspace.filter(|w| !w.is_empty()) {
            if let Some(file) = ws.file() {
                text.push_str(&key_of(file));
                text.push('\n');
            }
            if ws.file().is_none() && !ws.is_multi_root() {
                text.push_str(&key_of(&ws.folders()[0]));
                text.push('\n');
            }
        }
        let _ = fs::write(&self.path, text);
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windowless_entry_carries_the_marker_and_answers() {
        let (reg, rx) = Registration::start_windowless().expect("registry");
        let text = fs::read_to_string(&reg.path).unwrap();
        assert_eq!(text, format!("{}\n{WINDOWLESS}\n", reg.port));
        assert!(ask_raise(reg.port, None));
        assert!(rx.try_recv().is_ok());
    }

    #[test]
    fn tray_pick_round_trips_to_a_window_entry() {
        let (reg, rx) = Registration::start().expect("registry");
        let pick = Pick {
            command: Command::Screenshot,
            token: Some("tok".into()),
        };
        // Our own pid is skipped, so rename the entry the way another process would have it.
        let other = reg
            .path
            .with_file_name(format!("{}.fake", std::process::id()));
        fs::rename(&reg.path, &other).unwrap();
        assert!(forward_tray(&pick));
        let Ok(Request::Tray(got)) = rx.try_recv() else {
            panic!("expected a tray request");
        };
        assert_eq!(got, pick);
        let _ = fs::remove_file(&other);
    }

    #[test]
    fn raise_round_trip_and_stale_entry() {
        let (reg, rx) = Registration::start().expect("registry");
        let dir = std::env::temp_dir().join(format!("isengard-inst-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let ws = Workspace::from_folder(&dir);
        reg.set_workspace(Some(&ws));
        assert!(ask_raise(reg.port, None));
        assert!(matches!(rx.try_recv(), Ok(Request::Raise { .. })));
        drop(reg);
        assert!(!ask_raise(1, None));
        let _ = fs::remove_dir_all(&dir);
    }
}
