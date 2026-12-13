//! PTY lifecycle: open, spawn default shell, resize, tear down.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context as _, Result};
use parking_lot::Mutex;
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

/// Owns a live PTY session (master + child process).
pub struct PtySession {
    master: Arc<Mutex<Box<dyn MasterPty + Send>>>,
    _child: Box<dyn Child + Send + Sync>,
}

/// A program to run in a terminal tab instead of the default shell (e.g. the
/// agent's `--cli auth login`).
#[derive(Debug, Clone)]
pub struct TerminalCommand {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

impl PtySession {
    /// Opens a PTY and spawns `command` (or the user's default shell) in `cwd`.
    pub fn spawn(
        cwd: &Path,
        command: Option<&TerminalCommand>,
        shell_env: &[(String, String)],
        shell: Option<&str>,
        cols: u16,
        rows: u16,
    ) -> Result<(Self, Box<dyn Write + Send>, Box<dyn Read + Send>)> {
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("open PTY")?;

        let mut cmd = match command {
            Some(command) => {
                let mut cmd = CommandBuilder::new(&command.program);
                cmd.args(&command.args);
                for (key, value) in &command.env {
                    cmd.env(key, value);
                }
                cmd
            }
            None => {
                let program = interactive_shell(shell);
                let mut cmd = CommandBuilder::new(&program);
                cmd.args(shell_args(&program));
                let hooks = super::integration::hooks(&program);
                cmd.args(&hooks.args);
                for (key, value) in shell_env.iter().chain(&hooks.env) {
                    cmd.env(key, value);
                }
                cmd
            }
        };
        cmd.cwd(cwd);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");

        let child = pair
            .slave
            .spawn_command(cmd)
            .context("spawn shell in PTY")?;
        drop(pair.slave);

        let writer = pair.master.take_writer().context("PTY writer")?;
        let reader = pair.master.try_clone_reader().context("PTY reader")?;

        let master = Arc::new(Mutex::new(pair.master));
        Ok((
            Self {
                master,
                _child: child,
            },
            writer,
            reader,
        ))
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let _ = self.master.lock().resize(PtySize {
            cols,
            rows,
            pixel_width: 0,
            pixel_height: 0,
        });
    }

    /// A program other than the shell itself is running in the foreground
    /// (e.g. `npm run dev`, `sleep`). Unix only; Windows reports `false`.
    pub fn has_foreground_process(&self) -> bool {
        #[cfg(unix)]
        {
            let leader = self.master.lock().process_group_leader();
            match (leader, self._child.process_id()) {
                (Some(leader), Some(shell)) => i64::from(leader) != i64::from(shell),
                _ => false,
            }
        }
        #[cfg(not(unix))]
        false
    }

    /// Stop a task tab's program: SIGTERM to the foreground job and to the
    /// tab's own shell group (the `-c` shell may run the program inside it),
    /// SIGKILL for whatever survives ~1s, then hang up. Unix only.
    pub fn terminate_task(&mut self) {
        #[cfg(unix)]
        {
            let shell = self._child.process_id().map(|p| p as libc::pid_t);
            let mut groups: Vec<libc::pid_t> = Vec::new();
            groups.extend(self.master.lock().process_group_leader());
            if let Some(shell) = shell
                && !groups.contains(&shell)
            {
                groups.push(shell);
            }
            // SAFETY: plain signal syscalls on process groups we own.
            for group in &groups {
                unsafe { libc::killpg(*group, libc::SIGTERM) };
            }
            for _ in 0..10 {
                if groups.iter().all(|g| unsafe { libc::killpg(*g, 0) } != 0) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            for group in &groups {
                unsafe { libc::killpg(*group, libc::SIGKILL) };
            }
        }
        #[cfg(windows)]
        self.kill_tree();
        let _ = self._child.kill();
    }

    /// Stop what this terminal is running: SIGTERM to the foreground program
    /// (SIGKILL if it is still alive after ~1s), then hang up the shell.
    /// Used on quit so servers don't outlive the editor and hold their port.
    /// Unix only; elsewhere closing the PTY is all we do.
    pub fn terminate(&mut self) {
        #[cfg(unix)]
        {
            let shell = self._child.process_id().map(|p| p as libc::pid_t);
            let leader = self.master.lock().process_group_leader();
            if let (Some(group), Some(shell)) = (leader, shell)
                && group != shell
            {
                // SAFETY: plain signal syscalls on pids we own.
                unsafe { libc::killpg(group, libc::SIGTERM) };
                for _ in 0..10 {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    // Signal 0: does the group still exist?
                    if unsafe { libc::killpg(group, 0) } != 0 {
                        break;
                    }
                }
                unsafe { libc::killpg(group, libc::SIGKILL) };
            }
            if let Some(shell) = shell {
                unsafe { libc::kill(shell, libc::SIGHUP) };
            }
        }
        #[cfg(windows)]
        self.kill_tree();
        let _ = self._child.kill();
    }

    /// OS pid of the shell / program (root of the tab's process tree).
    pub fn pid(&self) -> Option<u32> {
        self._child.process_id()
    }

    /// The shell / program has exited. On Windows the ConPTY output pipe stays
    /// open until the pseudo console is closed, so the reader never sees EOF;
    /// and a program that leaves children behind keeps the pty open on Unix.
    /// Polling the shell is how a stopped service is noticed.
    pub fn has_exited(&mut self) -> bool {
        !matches!(self._child.try_wait(), Ok(None))
    }

    /// Exit code of the shell / program once it has exited.
    pub fn exit_code(&mut self) -> Option<u32> {
        self._child.try_wait().ok().flatten().map(|s| s.exit_code())
    }

    /// Windows: end the shell and everything it started (`java`, `mvn.cmd`, …).
    /// `Child::kill` only ends `cmd.exe` and would leave the server holding its
    /// port. Runs `taskkill` without waiting; it is also the last resort when a
    /// service ignores Ctrl+C.
    #[cfg(windows)]
    pub fn kill_tree(&self) {
        use std::os::windows::process::CommandExt as _;
        if let Some(pid) = self._child.process_id() {
            let _ = std::process::Command::new("taskkill")
                .args(["/PID", &pid.to_string(), "/T", "/F"])
                .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
                .spawn();
        }
    }

    /// End the shell process itself.
    pub fn kill_shell(&mut self) {
        let _ = self._child.kill();
    }

    pub fn master_handle(&self) -> Arc<Mutex<Box<dyn MasterPty + Send>>> {
        self.master.clone()
    }
}

/// End every process of `pids` that still runs (same pid *and* start time, so
/// a pid reused since is left alone): SIGTERM (Windows: `taskkill /F`), a few
/// seconds, then SIGKILL. Blocks for up to ~4 s: call it off the UI thread.
/// Returns the processes that survived.
pub fn kill_pids(pids: &[crate::resources::Pid]) -> Vec<crate::resources::Pid> {
    use std::time::Duration;
    let mut sampler = crate::resources::Sampler::new();
    let mut live = sampler.alive(pids);
    if live.is_empty() {
        return live;
    }
    let wait = |sampler: &mut crate::resources::Sampler,
                live: &mut Vec<crate::resources::Pid>,
                polls: u32| {
        for _ in 0..polls {
            std::thread::sleep(Duration::from_millis(200));
            *live = sampler.alive(live);
            if live.is_empty() {
                break;
            }
        }
    };
    #[cfg(unix)]
    {
        // SAFETY: plain signal syscalls on pids that were just checked to be
        // the processes we remembered.
        for (pid, _) in &live {
            unsafe { libc::kill(*pid as libc::pid_t, libc::SIGTERM) };
        }
        wait(&mut sampler, &mut live, 15);
        for (pid, _) in &live {
            unsafe { libc::kill(*pid as libc::pid_t, libc::SIGKILL) };
        }
        wait(&mut sampler, &mut live, 5);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // Per pid, not only the shell with `/T`: once `cmd` has exited its
        // children are orphans and a tree kill from `cmd` finds nothing.
        for (pid, _) in &live {
            let _ = std::process::Command::new("taskkill")
                .args(["/PID", &pid.to_string(), "/T", "/F"])
                .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
                .status();
        }
        wait(&mut sampler, &mut live, 15);
    }
    live
}

/// `$SHELL` on Unix; `ComSpec` then `powershell` on Windows.
pub fn default_shell() -> String {
    #[cfg(windows)]
    {
        std::env::var("ComSpec")
            .or_else(|_| std::env::var("PSModulePath").map(|_| "powershell.exe".into()))
            .unwrap_or_else(|_| "powershell.exe".into())
    }
    #[cfg(not(windows))]
    {
        std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into())
    }
}

/// A shell offered for new terminal tabs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellChoice {
    pub label: String,
    /// Full path (or a name on `PATH`) stored in the config.
    pub program: String,
}

/// The shell a new terminal tab runs: the configured one while it still
/// exists, else [`default_shell`].
pub fn interactive_shell(configured: Option<&str>) -> String {
    match configured.map(str::trim).filter(|s| !s.is_empty()) {
        Some(shell) if Path::new(shell).is_file() || find_on_path(shell).is_some() => {
            shell.to_string()
        }
        Some(shell) => {
            log::warn!("terminal: shell {shell:?} not found, using the default");
            default_shell()
        }
        None => default_shell(),
    }
}

/// Arguments that start `program` as an interactive login shell.
fn shell_args(program: &str) -> Vec<&'static str> {
    let name = Path::new(program)
        .file_stem()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if cfg!(windows) {
        // Git Bash only sources /etc/profile (PATH, MSYS setup) as a login shell.
        return if name == "bash" || name == "sh" {
            vec!["--login", "-i"]
        } else {
            Vec::new()
        };
    }
    // Like Terminal.app: a login shell reads ~/.zprofile (Homebrew
    // `shellenv`, …), which a Finder-launched app does not inherit.
    if cfg!(target_os = "macos") {
        vec!["-l"]
    } else {
        Vec::new()
    }
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths)
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
}

/// Shells found on this machine, for the "Terminal shell" picker.
pub fn available_shells() -> Vec<ShellChoice> {
    let mut found: Vec<ShellChoice> = Vec::new();
    let mut add = |label: &str, path: PathBuf| {
        let program = path.to_string_lossy().into_owned();
        if path.is_file() && !found.iter().any(|s| s.program == program) {
            found.push(ShellChoice {
                label: label.to_string(),
                program,
            });
        }
    };
    if cfg!(windows) {
        let var = |k: &str| std::env::var_os(k).map(PathBuf::from);
        let mut git_roots: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)"]
            .iter()
            .filter_map(|k| var(k))
            .map(|p| p.join("Git"))
            .collect();
        git_roots.extend(var("LOCALAPPDATA").map(|p| p.join("Programs").join("Git")));
        // `git.exe` is in `<Git>\cmd`; covers custom install folders.
        if let Some(git) = find_on_path("git.exe") {
            git_roots.extend(git.parent().and_then(Path::parent).map(Path::to_path_buf));
        }
        for root in git_roots {
            add("Git Bash", root.join("bin").join("bash.exe"));
        }
        for (label, name) in [
            ("PowerShell 7", "pwsh.exe"),
            ("Windows PowerShell", "powershell.exe"),
            ("Command Prompt", "cmd.exe"),
            ("WSL", "wsl.exe"),
        ] {
            if let Some(path) = find_on_path(name) {
                add(label, path);
            }
        }
        if let Some(root) = var("SystemRoot") {
            let system32 = root.join("System32");
            add("Command Prompt", system32.join("cmd.exe"));
            add("WSL", system32.join("wsl.exe"));
            add(
                "Windows PowerShell",
                system32
                    .join("WindowsPowerShell")
                    .join("v1.0")
                    .join("powershell.exe"),
            );
        }
    } else {
        let listed = std::fs::read_to_string("/etc/shells").unwrap_or_default();
        let current = std::env::var("SHELL").ok();
        for line in listed.lines().map(str::trim) {
            if !line.is_empty() && !line.starts_with('#') {
                add(&shell_label(line), PathBuf::from(line));
            }
        }
        if let Some(shell) = current {
            add(&shell_label(&shell), PathBuf::from(shell));
        }
    }
    found
}

fn shell_label(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned())
}

/// Preferred cwd for a new session: first workspace folder, else home.
pub fn default_cwd(workspace_folders: &[PathBuf]) -> PathBuf {
    workspace_folders
        .first()
        .cloned()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn detects_a_foreground_process() {
        let shell = TerminalCommand {
            program: PathBuf::from("/bin/sh"),
            args: vec!["-i".into()],
            env: Vec::new(),
        };
        let (session, mut writer, _reader) =
            PtySession::spawn(Path::new("/tmp"), Some(&shell), &[], None, 80, 24).unwrap();
        assert!(!session.has_foreground_process(), "idle shell prompt");
        writer.write_all(b"sleep 30\n").unwrap();
        let mut busy = false;
        for _ in 0..50 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            if session.has_foreground_process() {
                busy = true;
                break;
            }
        }
        assert!(busy, "sleep should be the foreground process");
        let group = session.master.lock().process_group_leader().unwrap();
        let mut session = session;
        session.terminate();
        let gone = (0..30).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(100));
            // SAFETY: signal 0 only probes for the process group.
            unsafe { libc::killpg(group, 0) != 0 }
        });
        assert!(gone, "terminate should kill the foreground process");
    }

    #[test]
    fn default_cwd_prefers_first_workspace_folder() {
        let folders = vec![PathBuf::from("/tmp/a"), PathBuf::from("/tmp/b")];
        assert_eq!(default_cwd(&folders), PathBuf::from("/tmp/a"));
    }

    #[test]
    fn default_cwd_falls_back_without_folders() {
        let cwd = default_cwd(&[]);
        assert!(!cwd.as_os_str().is_empty());
    }

    #[test]
    fn interactive_shell_falls_back_when_missing_or_unset() {
        assert_eq!(interactive_shell(None), default_shell());
        assert_eq!(interactive_shell(Some("  ")), default_shell());
        assert_eq!(
            interactive_shell(Some("/no/such/shell")),
            default_shell(),
            "a stale path must not break new tabs"
        );
    }

    /// Real shell in a PTY: our hooks must report the failing commands (and
    /// only those: success and Ctrl+C's 130 are not failures). Skipped when
    /// the shell is not installed.
    #[cfg(unix)]
    fn assert_hooks_report_failures(shell: &str) {
        use crate::terminal::shell_marks::ShellMarks;
        if find_on_path(shell).is_none() {
            eprintln!("skipped: {shell} is not installed");
            return;
        }
        let (_session, mut writer, mut reader) =
            PtySession::spawn(Path::new("/tmp"), None, &[], Some(shell), 80, 24).unwrap();
        writer
            .write_all(b"true\nfalse\nsh -c 'exit 130'\nsh -c 'exit 3'\nprintf 'done-%s\\n' 42\n")
            .unwrap();
        let (mut marks, mut failures, mut seen) =
            (ShellMarks::default(), Vec::new(), String::new());
        let mut buf = [0u8; 1024];
        // The last command's own mark arrives after its output.
        while failures.len() < 2 && seen.len() < 16384 {
            let n = reader.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            failures.extend(marks.feed(&buf[..n]));
            seen.push_str(&String::from_utf8_lossy(&buf[..n]));
        }
        assert_eq!(failures, vec![1, 3], "{shell}: got {seen:?}");
        assert!(!seen.contains("zsh-newuser-install"), "{seen:?}");
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn bash_hooks_report_failed_commands() {
        assert!(find_on_path("bash").is_some(), "bash is required on Linux");
        assert_hooks_report_failures("bash");
    }

    #[cfg(unix)]
    #[test]
    fn zsh_hooks_report_failed_commands() {
        assert_hooks_report_failures("zsh");
    }

    #[cfg(unix)]
    #[test]
    fn fish_hooks_report_failed_commands() {
        assert_hooks_report_failures("fish");
    }

    #[cfg(unix)]
    #[test]
    fn configured_shell_runs_in_new_tab() {
        let (_session, mut writer, mut reader) =
            PtySession::spawn(Path::new("/tmp"), None, &[], Some("/bin/sh"), 80, 24).unwrap();
        writer.write_all(b"echo shell=$0\n").unwrap();
        let mut seen = String::new();
        let mut buf = [0u8; 256];
        while !seen.contains("shell=/bin/sh") && seen.len() < 4096 {
            let n = reader.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            seen.push_str(&String::from_utf8_lossy(&buf[..n]));
        }
        assert!(seen.contains("shell=/bin/sh"), "got {seen:?}");
    }

    #[cfg(unix)]
    #[test]
    fn available_shells_lists_existing_programs() {
        let shells = available_shells();
        assert!(!shells.is_empty());
        assert!(shells.iter().all(|s| Path::new(&s.program).is_file()));
    }

    #[test]
    fn default_shell_is_nonempty() {
        assert!(!default_shell().is_empty());
    }
}
