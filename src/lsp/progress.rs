//! A language server's own progress reports: jdtls `language/status` (project
//! import) and the standard `$/progress` work-done notifications (indexing,
//! type-checking, …). Shown in the status bar while they run.
use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde_json::Value;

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

/// How long a successful import stays on screen. A warning stays until the
/// next import starts.
pub const OUTCOME_SHOWN: Duration = Duration::from_secs(8);

/// How the last project import of a server ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncOutcome {
    /// `None` = imported cleanly; `Some(why)` = finished with problems.
    pub problem: Option<String>,
    pub at: Instant,
}

impl SyncOutcome {
    pub fn is_visible(&self, now: Instant) -> bool {
        self.problem.is_some() || now.saturating_duration_since(self.at) < OUTCOME_SHOWN
    }
}

/// One `$/progress` work-done task of a server (`Indexing 40%`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkItem {
    pub title: String,
    pub message: String,
    pub percent: Option<u8>,
    pub updated: Instant,
}

impl WorkItem {
    /// Still reporting recently (a server that never sends `end` must not spin
    /// forever).
    pub fn is_busy(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.updated) < PROGRESS_STALE
    }

    /// Short status-bar text: `40% Indexing · src/main.rs`.
    pub fn short(&self) -> String {
        let mut text = String::new();
        if let Some(p) = self.percent {
            text.push_str(&format!("{p}% "));
        }
        text.push_str(&self.title);
        if !self.message.is_empty() {
            if !self.title.is_empty() {
                text.push_str(" · ");
            }
            text.push_str(&self.message);
        }
        cut_text(text.trim().to_string())
    }
}

const MAX_SHORT: usize = 44;

fn cut_text(text: String) -> String {
    if text.chars().count() <= MAX_SHORT {
        return text;
    }
    let cut: String = text.chars().take(MAX_SHORT - 1).collect();
    format!("{cut}…")
}

/// Status-bar name of a server (by process key).
pub fn server_label(key: &str) -> String {
    match key {
        "typescript-language-server" | "tsserver" | "vtsls" => "TypeScript".into(),
        "jdtls" => "Java".into(),
        other => other.to_string(),
    }
}

/// The latest start-up report of each server (by process key).
#[derive(Debug, Default)]
pub struct ProgressBoard {
    map: HashMap<String, ServerProgress>,
    /// `$/progress` tasks by (server, token).
    work: HashMap<(String, String), WorkItem>,
    /// How each server's last import ended.
    outcome: HashMap<String, SyncOutcome>,
    /// A problem `ProjectStatus` reported during the running import.
    problem: HashMap<String, String>,
}

impl ProgressBoard {
    /// Apply a `language/status` report. Returns whether the display changed.
    pub fn apply(&mut self, server: &str, kind: &str, message: &str, now: Instant) -> bool {
        if kind == "ProjectStatus" {
            // jdtls: `OK`, or a warning when the build has errors (broken
            // dependency, bad pom).
            let ok = message.trim().eq_ignore_ascii_case("ok");
            if ok {
                self.problem.remove(server);
                return false;
            }
            let why = message.trim().to_string();
            self.problem.insert(server.to_string(), why.clone());
            self.outcome.insert(
                server.to_string(),
                SyncOutcome {
                    problem: Some(why),
                    at: now,
                },
            );
            return true;
        }
        let Some((phase, percent, text)) = parse_language_status(kind, message) else {
            return false;
        };
        let was_starting = self
            .map
            .get(server)
            .is_some_and(|p| p.phase == ProgressPhase::Starting);
        match phase {
            ProgressPhase::Starting => {
                if !was_starting {
                    self.problem.remove(server);
                }
                self.outcome.remove(server);
            }
            ProgressPhase::Ready if was_starting => {
                self.outcome.insert(
                    server.to_string(),
                    SyncOutcome {
                        problem: self.problem.get(server).cloned(),
                        at: now,
                    },
                );
            }
            ProgressPhase::Error => {
                self.outcome.remove(server);
            }
            ProgressPhase::Ready => {}
        }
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

    /// Apply a `$/progress` notification's `value` (`begin` / `report` /
    /// `end`). Returns whether the display changed.
    pub fn apply_work(&mut self, server: &str, token: &str, value: &Value, now: Instant) -> bool {
        let key = (server.to_string(), token.to_string());
        let text = |k: &str| value.get(k).and_then(Value::as_str).unwrap_or_default();
        let percent = value
            .get("percentage")
            .and_then(Value::as_u64)
            .map(|p| p.min(100) as u8);
        match value.get("kind").and_then(Value::as_str) {
            Some("begin") => {
                self.work.insert(
                    key,
                    WorkItem {
                        title: text("title").to_string(),
                        message: text("message").to_string(),
                        percent,
                        updated: now,
                    },
                );
                true
            }
            Some("report") => {
                let Some(item) = self.work.get_mut(&key) else {
                    return false;
                };
                if value.get("message").is_some() {
                    item.message = text("message").to_string();
                }
                if percent.is_some() {
                    item.percent = percent;
                }
                item.updated = now;
                true
            }
            Some("end") => self.work.remove(&key).is_some(),
            _ => false,
        }
    }

    /// Running `$/progress` tasks, newest report first.
    pub fn busy_work(&self, now: Instant) -> Vec<(&str, &WorkItem)> {
        let mut items: Vec<(&str, &WorkItem)> = self
            .work
            .iter()
            .filter(|(_, item)| item.is_busy(now))
            .map(|((server, _), item)| (server.as_str(), item))
            .collect();
        items.sort_by(|a, b| b.1.updated.cmp(&a.1.updated).then(a.0.cmp(b.0)));
        items
    }

    /// How `server`'s last import ended, while it is worth showing.
    pub fn outcome(&self, server: &str, now: Instant) -> Option<&SyncOutcome> {
        self.outcome.get(server).filter(|o| o.is_visible(now))
    }

    pub fn remove(&mut self, server: &str) {
        self.outcome.remove(server);
        self.problem.remove(server);
        self.map.remove(server);
        self.work.retain(|(s, _), _| s != server);
    }

    pub fn clear(&mut self) {
        self.map.clear();
        self.work.clear();
        self.outcome.clear();
        self.problem.clear();
    }
}

/// Interpret a `language/status` report. `None` for kinds that say nothing
/// about progress (`Message`, …; `ProjectStatus` is handled by the board).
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
            "OK changes nothing by itself"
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

    #[test]
    fn work_done_progress_begins_reports_and_ends() {
        use serde_json::json;
        let mut board = ProgressBoard::default();
        let t0 = Instant::now();
        assert!(board.apply_work(
            "rust-analyzer",
            "t1",
            &json!({"kind": "begin", "title": "Indexing", "percentage": 0}),
            t0
        ));
        assert!(board.apply_work(
            "rust-analyzer",
            "t1",
            &json!({"kind": "report", "message": "3/10", "percentage": 30}),
            t0
        ));
        let busy = board.busy_work(t0);
        assert_eq!(busy.len(), 1);
        assert_eq!(busy[0].1.short(), "30% Indexing · 3/10");
        assert!(board.busy_work(t0 + PROGRESS_STALE * 2).is_empty(), "stale");
        assert!(!board.apply_work("rust-analyzer", "nope", &json!({"kind": "report"}), t0));
        assert!(board.apply_work("rust-analyzer", "t1", &json!({"kind": "end"}), t0));
        assert!(board.busy_work(t0).is_empty());

        board.apply_work("tsserver", "a", &json!({"kind": "begin", "title": "x"}), t0);
        board.remove("tsserver");
        assert!(
            board.busy_work(t0).is_empty(),
            "stopping a server clears it"
        );
    }

    #[test]
    fn an_import_ends_in_success_or_a_lasting_problem() {
        let mut board = ProgressBoard::default();
        let t0 = Instant::now();
        let later = t0 + Duration::from_secs(1);
        // Clean import: visible for a while, then gone.
        board.apply("jdtls", "Starting", "10% Starting Java Language Server", t0);
        assert!(board.outcome("jdtls", t0).is_none(), "still running");
        board.apply("jdtls", "ServiceReady", "ServiceReady", later);
        let ok = board.outcome("jdtls", later).unwrap();
        assert_eq!(ok.problem, None);
        assert!(board.outcome("jdtls", later + OUTCOME_SHOWN * 2).is_none());

        // A new import clears it; a ProjectStatus warning sticks.
        board.apply(
            "jdtls",
            "Starting",
            "5% Starting Java Language Server",
            later,
        );
        assert!(board.outcome("jdtls", later).is_none());
        board.apply("jdtls", "ProjectStatus", "WARNING", later);
        board.apply("jdtls", "ServiceReady", "ServiceReady", later);
        let bad = board.outcome("jdtls", later + OUTCOME_SHOWN * 10).unwrap();
        assert_eq!(bad.problem.as_deref(), Some("WARNING"));

        // The next clean import replaces the warning.
        board.apply(
            "jdtls",
            "Starting",
            "5% Starting Java Language Server",
            later,
        );
        board.apply("jdtls", "ServiceReady", "ServiceReady", later);
        assert_eq!(board.outcome("jdtls", later).unwrap().problem, None);
    }
}
