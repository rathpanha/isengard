//! A language server's own start-up report (jdtls `language/status`): shown in
//! the status bar while a project imports.
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// How long a "starting" report stays believable without a newer one.
pub const PROGRESS_STALE: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgressPhase {
    Starting,
    Ready,
    Error,
}

/// What a server reports about its own start-up (jdtls: project import).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerProgress {
    pub phase: ProgressPhase,
    pub percent: Option<u8>,
    pub message: String,
    pub updated: Instant,
}

impl ServerProgress {
    /// Still starting and heard from recently (a server that goes quiet
    /// mid-import must not spin forever).
    pub fn is_busy(&self, now: Instant) -> bool {
        self.phase == ProgressPhase::Starting
            && now.saturating_duration_since(self.updated) < PROGRESS_STALE
    }

    /// Short status-bar text: `24% Importing project common`.
    pub fn short(&self) -> String {
        const MAX: usize = 44;
        let text = match self.percent {
            Some(p) if self.message.is_empty() => format!("{p}%"),
            Some(p) => format!("{p}% {}", self.message),
            None => self.message.clone(),
        };
        if text.chars().count() <= MAX {
            return text;
        }
        let cut: String = text.chars().take(MAX - 1).collect();
        format!("{cut}…")
    }
}

/// The latest start-up report of each server (by process key).
#[derive(Debug, Default)]
pub struct ProgressBoard {
    map: HashMap<String, ServerProgress>,
}

impl ProgressBoard {
    /// Apply a `language/status` report. Returns whether the display changed.
    pub fn apply(&mut self, server: &str, kind: &str, message: &str, now: Instant) -> bool {
        let Some((phase, percent, text)) = parse_language_status(kind, message) else {
            return false;
        };
        let keep = self.map.get(server).and_then(|p| p.percent);
        self.map.insert(
            server.to_string(),
            ServerProgress {
                phase,
                // A report without a percentage keeps the last one.
                percent: percent.or(if phase == ProgressPhase::Starting {
                    keep
                } else {
                    None
                }),
                message: text,
                updated: now,
            },
        );
        true
    }

    pub fn get(&self, server: &str) -> Option<&ServerProgress> {
        self.map.get(server)
    }

    pub fn remove(&mut self, server: &str) {
        self.map.remove(server);
    }

    pub fn clear(&mut self) {
        self.map.clear();
    }
}

/// Interpret a `language/status` report. `None` for kinds that say nothing
/// about progress (`ProjectStatus`, `Message`, …).
pub fn parse_language_status(
    kind: &str,
    message: &str,
) -> Option<(ProgressPhase, Option<u8>, String)> {
    const PREFIX: &str = "Starting Java Language Server";
    match kind {
        "Starting" => {
            // `24% Starting Java Language Server - Importing project common`
            let (percent, rest) = match message.split_once('%') {
                Some((p, rest)) => (p.trim().parse::<u8>().ok(), rest.trim()),
                None => (None, message.trim()),
            };
            let detail = rest
                .strip_prefix(PREFIX)
                .map_or(rest, |r| r.trim_start_matches([' ', '-']))
                .trim();
            Some((ProgressPhase::Starting, percent, detail.to_string()))
        }
        "Started" | "ServiceReady" => Some((ProgressPhase::Ready, None, String::new())),
        "Error" => Some((ProgressPhase::Error, None, message.to_string())),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jdtls_reports_are_understood() {
        let p = parse_language_status(
            "Starting",
            "24% Starting Java Language Server - Importing project common",
        )
        .unwrap();
        assert_eq!(
            p,
            (
                ProgressPhase::Starting,
                Some(24),
                "Importing project common".into()
            )
        );
        let p = parse_language_status("Starting", "0% Starting Java Language Server").unwrap();
        assert_eq!(p, (ProgressPhase::Starting, Some(0), String::new()));
        let p = parse_language_status("Starting", "Init...").unwrap();
        assert_eq!(p, (ProgressPhase::Starting, None, "Init...".into()));
        assert_eq!(
            parse_language_status("Started", "Ready").unwrap().0,
            ProgressPhase::Ready
        );
        assert_eq!(
            parse_language_status("ServiceReady", "ServiceReady")
                .unwrap()
                .0,
            ProgressPhase::Ready
        );
        let e = parse_language_status("Error", "Out of memory").unwrap();
        assert_eq!((e.0, e.2.as_str()), (ProgressPhase::Error, "Out of memory"));
        assert!(parse_language_status("ProjectStatus", "OK").is_none());
    }

    #[test]
    fn a_quiet_import_stops_looking_busy_and_ready_clears_it() {
        let mut host = ProgressBoard::default();
        let t0 = Instant::now();
        host.apply(
            "jdtls",
            "Starting",
            "40% Starting Java Language Server - Refreshing",
            t0,
        );
        let progress = host.get("jdtls").unwrap();
        assert!(progress.is_busy(t0 + Duration::from_secs(5)));
        assert!(
            !progress.is_busy(t0 + PROGRESS_STALE + Duration::from_secs(1)),
            "stale"
        );
        assert_eq!(progress.short(), "40% Refreshing");

        // A report with no percentage keeps the last one.
        host.apply("jdtls", "Starting", "Building workspace", t0);
        assert_eq!(host.get("jdtls").unwrap().percent, Some(40));

        host.apply("jdtls", "ServiceReady", "ServiceReady", t0);
        assert!(!host.get("jdtls").unwrap().is_busy(t0));
        assert!(
            !host.apply("jdtls", "ProjectStatus", "OK", t0),
            "ignored kind"
        );
    }

    #[test]
    fn long_messages_are_cut() {
        let p = ServerProgress {
            phase: ProgressPhase::Starting,
            percent: Some(7),
            message: "x".repeat(80),
            updated: Instant::now(),
        };
        assert!(p.short().chars().count() <= 44);
        assert!(p.short().ends_with('…'));
    }
}
