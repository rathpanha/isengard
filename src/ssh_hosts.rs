//! Read the user's SSH aliases (`Host` entries) from `~/.ssh/config`.
//!
//! Read-only: keys and agents stay with `ssh` itself. Wildcard / negated
//! patterns are skipped (they are not connectable names).

use std::path::{Path, PathBuf};

/// Includes nested deeper than this are ignored (cycle guard).
const MAX_INCLUDE_DEPTH: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshHost {
    pub alias: String,
    pub host_name: Option<String>,
    pub user: Option<String>,
    pub port: Option<String>,
    /// File holding the entry (`~/.ssh/config` or an included file).
    pub file: PathBuf,
    /// First and last (0-based) line of the entry's `Host` block.
    pub lines: (usize, usize),
}

impl SshHost {
    /// `user@host:port` from whatever the entry sets (empty when none).
    pub fn target(&self) -> String {
        let mut out = String::new();
        if let Some(user) = &self.user {
            out.push_str(user);
            out.push('@');
        }
        if let Some(host) = &self.host_name {
            out.push_str(host);
        }
        if let Some(port) = &self.port {
            out.push(':');
            out.push_str(port);
        }
        out
    }
}

/// `~/.ssh/config`, if a home directory is known.
pub fn default_config_path() -> Option<PathBuf> {
    dirs::home_dir().map(|home| home.join(".ssh").join("config"))
}

/// Aliases from the default config (empty when it is missing or unreadable).
pub fn load() -> Vec<SshHost> {
    default_config_path()
        .map(|path| load_from(&path))
        .unwrap_or_default()
}

/// Aliases from `path`, following `Include`. Relative includes resolve against
/// the config's own directory (`~/.ssh`), as OpenSSH does for user configs.
pub fn load_from(path: &Path) -> Vec<SshHost> {
    let base = path.parent().unwrap_or(Path::new("."));
    let mut hosts: Vec<SshHost> = Vec::new();
    parse_file(path, base, 0, &mut hosts);
    hosts
}

fn parse_file(path: &Path, base: &Path, depth: usize, hosts: &mut Vec<SshHost>) {
    if depth > MAX_INCLUDE_DEPTH {
        return;
    }
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    // Entries of the `Host` block being read (indexes into `hosts`).
    let mut current: Vec<usize> = Vec::new();
    for (ix, line) in text.lines().enumerate() {
        let Some((key, value)) = split_directive(line) else {
            continue;
        };
        let key = key.to_ascii_lowercase();
        if key != "host" {
            for &h in &current {
                hosts[h].lines.1 = ix;
            }
        }
        match key.as_str() {
            "host" => {
                current.clear();
                for alias in value.split_whitespace() {
                    let alias = alias.trim_matches('"');
                    if alias.is_empty()
                        || alias.starts_with('!')
                        || alias.contains(['*', '?'])
                        || hosts.iter().any(|h| h.alias == alias)
                    {
                        continue;
                    }
                    hosts.push(SshHost {
                        alias: alias.to_string(),
                        host_name: None,
                        user: None,
                        port: None,
                        file: path.to_path_buf(),
                        lines: (ix, ix),
                    });
                    current.push(hosts.len() - 1);
                }
            }
            "match" => current.clear(),
            "include" => {
                for pattern in value.split_whitespace() {
                    for file in expand_include(pattern.trim_matches('"'), base) {
                        parse_file(&file, base, depth + 1, hosts);
                    }
                }
            }
            "hostname" => set_first(hosts, &current, value, |h| &mut h.host_name),
            "user" => set_first(hosts, &current, value, |h| &mut h.user),
            "port" => set_first(hosts, &current, value, |h| &mut h.port),
            _ => {}
        }
    }
}

/// `Key value` or `Key=value`; `None` for blanks and comments.
fn split_directive(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let at = line.find(|c: char| c.is_whitespace() || c == '=')?;
    let (key, rest) = line.split_at(at);
    let value = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '=');
    let value = value.trim().trim_matches('"');
    (!value.is_empty()).then_some((key, value))
}

/// OpenSSH keeps the first value it sees for a keyword.
fn set_first(
    hosts: &mut [SshHost],
    current: &[usize],
    value: &str,
    field: impl Fn(&mut SshHost) -> &mut Option<String>,
) {
    for &ix in current {
        let slot = field(&mut hosts[ix]);
        if slot.is_none() {
            *slot = Some(value.to_string());
        }
    }
}

/// Files an `Include` pattern names. `~/` and relative paths are resolved;
/// `*` / `?` are supported in the file-name part only (the common case,
/// e.g. `config.d/*`).
fn expand_include(pattern: &str, base: &Path) -> Vec<PathBuf> {
    let path = if let Some(rest) = pattern.strip_prefix("~/") {
        match dirs::home_dir() {
            Some(home) => home.join(rest),
            None => return Vec::new(),
        }
    } else if Path::new(pattern).is_absolute() {
        PathBuf::from(pattern)
    } else {
        base.join(pattern)
    };
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return Vec::new();
    };
    if !name.contains(['*', '?']) {
        return vec![path];
    }
    let dir = path.parent().unwrap_or(Path::new("."));
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_str()
                .is_some_and(|n| wildcard_match(name, n))
        })
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    files.sort();
    files
}

/// `*` / `?` wildcard match of the whole of `text`.
fn wildcard_match(pattern: &str, text: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    let (mut pi, mut ti) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Vec<SshHost> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config");
        std::fs::write(&path, text).unwrap();
        load_from(&path)
    }

    fn aliases(hosts: &[SshHost]) -> Vec<&str> {
        hosts.iter().map(|h| h.alias.as_str()).collect()
    }

    #[test]
    fn reads_aliases_with_details_in_file_order() {
        let hosts = parse(
            "# comment\nHost web\n  HostName 10.0.0.1\n  User deploy\n  Port 2222\n\nHost db\n  hostname db.example.com\n",
        );
        assert_eq!(aliases(&hosts), ["web", "db"]);
        assert_eq!(hosts[0].target(), "deploy@10.0.0.1:2222");
        assert_eq!(hosts[0].lines, (1, 4));
        assert_eq!(hosts[1].lines, (6, 7));
        assert_eq!(hosts[1].target(), "db.example.com");
    }

    #[test]
    fn one_host_line_yields_every_alias_and_skips_patterns() {
        let hosts = parse("Host a b *.corp !c d?\n  User me\nHost *\n  User all\n");
        assert_eq!(aliases(&hosts), ["a", "b"]);
        assert_eq!(hosts[1].user.as_deref(), Some("me"));
    }

    #[test]
    fn equals_syntax_first_value_wins_and_duplicates_collapse() {
        let hosts = parse("Host=x\n  HostName=one\n  HostName two\nHost x\n");
        assert_eq!(aliases(&hosts), ["x"]);
        assert_eq!(hosts[0].host_name.as_deref(), Some("one"));
    }

    #[test]
    fn match_blocks_do_not_leak_into_the_previous_host() {
        let hosts = parse("Host a\nMatch host b\n  User other\n");
        assert_eq!(hosts[0].user, None);
    }

    #[test]
    fn include_follows_relative_globs() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("conf.d")).unwrap();
        std::fs::write(dir.path().join("conf.d/one"), "Host inc1\n").unwrap();
        std::fs::write(dir.path().join("conf.d/two"), "Host inc2\n").unwrap();
        let path = dir.path().join("config");
        std::fs::write(&path, "Include conf.d/*\nHost top\n").unwrap();
        assert_eq!(aliases(&load_from(&path)), ["inc1", "inc2", "top"]);
    }

    #[test]
    fn include_cycle_terminates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config");
        std::fs::write(&path, "Include config\nHost a\n").unwrap();
        assert!(aliases(&load_from(&path)).contains(&"a"));
    }

    #[test]
    fn missing_file_is_empty() {
        assert!(load_from(Path::new("/nonexistent/ssh/config")).is_empty());
    }
}
