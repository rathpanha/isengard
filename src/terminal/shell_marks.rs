//! Reads the shell-integration marks (`OSC 133`) our shell hooks print: `C` as
//! a command starts and `D;<exit>` as it ends. The terminal emulator ignores
//! them, so they never show; we only need to know when a command failed.

const PREFIX: &[u8] = b"\x1b]133;";
/// A mark is a few bytes; anything longer is not one of ours.
const MAX_MARK: usize = 32;

#[derive(Default)]
pub struct ShellMarks {
    /// Unfinished mark carried over from the previous chunk.
    pending: Vec<u8>,
    /// A command started (`C`) and has not ended yet, so an empty Enter after
    /// a failure (a bare `D`) does not count again.
    running: bool,
}

impl ShellMarks {
    /// Scan one PTY chunk. Returns the exit code of the first command in it
    /// that failed (Ctrl+C, 130, is not a failure).
    pub fn feed(&mut self, bytes: &[u8]) -> Option<i32> {
        self.pending.extend_from_slice(bytes);
        let mut failed = None;
        let mut at = 0;
        loop {
            let rest = &self.pending[at..];
            let Some(start) = find(rest, PREFIX) else {
                // Keep a possible half-written prefix for the next chunk.
                let keep = (1..PREFIX.len().min(rest.len() + 1))
                    .rev()
                    .find(|&n| rest.ends_with(&PREFIX[..n]))
                    .unwrap_or(0);
                at = self.pending.len() - keep;
                break;
            };
            let body = &rest[start + PREFIX.len()..];
            let Some(end) = body.iter().position(|&b| b == 0x07 || b == 0x1b) else {
                at += start;
                if self.pending.len() - at > MAX_MARK {
                    at = self.pending.len();
                }
                break;
            };
            match body[0] {
                b'C' => self.running = true,
                b'D' => {
                    let code = std::str::from_utf8(&body[..end])
                        .ok()
                        .and_then(|m| m.strip_prefix("D;"))
                        .and_then(|c| c.trim().parse::<i32>().ok());
                    if std::mem::take(&mut self.running)
                        && let Some(code) = code.filter(|c| !matches!(c, 0 | 130))
                    {
                        failed.get_or_insert(code);
                    }
                }
                _ => {}
            }
            at += start + PREFIX.len() + end;
        }
        self.pending.drain(..at);
        failed
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(code: i32) -> Vec<u8> {
        format!("\x1b]133;C\x07out\r\n\x1b]133;D;{code}\x07$ ").into_bytes()
    }

    #[test]
    fn failing_command_is_reported_once() {
        let mut m = ShellMarks::default();
        assert_eq!(m.feed(&run(1)), Some(1));
        // An empty Enter prints a bare `D;1` with no `C` before it.
        assert_eq!(m.feed(b"\x1b]133;D;1\x07"), None);
    }

    #[test]
    fn success_and_ctrl_c_are_not_failures() {
        let mut m = ShellMarks::default();
        assert_eq!(m.feed(&run(0)), None);
        assert_eq!(m.feed(&run(130)), None);
    }

    #[test]
    fn mark_split_across_chunks() {
        let mut m = ShellMarks::default();
        let all = run(2);
        for chunk in all.chunks(3) {
            if let Some(code) = m.feed(chunk) {
                assert_eq!(code, 2);
                return;
            }
        }
        panic!("never reported");
    }

    #[test]
    fn string_terminator_and_noise() {
        let mut m = ShellMarks::default();
        assert_eq!(
            m.feed(b"\x1b[31mred\x1b[0m\x1b]133;C\x1b\\x\x1b]133;D;7\x1b\\"),
            Some(7)
        );
    }
}
