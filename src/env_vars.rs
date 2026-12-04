//! Environment variables for service launches: the data model, `.env`
//! parsing, validation, global + per-service merging and the `${NAME}`
//! placeholder scan. Pure logic — no UI, no process spawning — so it is unit
//! tested here. The list type is generic on purpose: a later "local overrides"
//! panel (e.g. Nacos failover files) can reuse [`EnvVar`] and the editor.

use std::collections::HashSet;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::path::Path;

use serde::{Deserialize, Serialize};

/// One variable of a list. `enabled = false` keeps it stored but out of the
/// launched process; `secret` masks the value in the UI.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvVar {
    pub key: String,
    #[serde(default)]
    pub value: String,
    #[serde(default = "enabled_default")]
    pub enabled: bool,
    #[serde(default)]
    pub secret: bool,
}

fn enabled_default() -> bool {
    true
}

impl EnvVar {
    pub fn new(key: &str, value: &str) -> Self {
        Self {
            key: key.to_string(),
            value: value.to_string(),
            enabled: true,
            secret: looks_secret(key),
        }
    }
}

/// `Debug` never shows a secret's value, so `{:?}` of a config or a list
/// cannot leak it into a log.
impl fmt::Debug for EnvVar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EnvVar")
            .field("key", &self.key)
            .field("value", &if self.secret { "***" } else { &self.value })
            .field("enabled", &self.enabled)
            .field("secret", &self.secret)
            .finish()
    }
}

/// Where an effective value came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Global,
    Service,
    /// Not configured in Isengard: it only exists in Isengard's own process
    /// environment (a shell profile, the desktop session, …).
    Inherited,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::Global => "global",
            Source::Service => "service",
            Source::Inherited => "inherited from Isengard's environment",
        }
    }
}

/// One entry of the merged environment.
#[derive(Clone, PartialEq, Eq)]
pub struct Effective {
    pub key: String,
    pub value: String,
    pub source: Source,
    pub secret: bool,
    /// A service value that replaced a global one.
    pub overrides_global: bool,
}

impl fmt::Debug for Effective {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Effective")
            .field("key", &self.key)
            .field("value", &if self.secret { "***" } else { &self.value })
            .field("source", &self.source)
            .finish()
    }
}

/// A template for the four variables the Nacos-configured services need. The
/// values are placeholders (never real addresses or credentials) that the user
/// must replace.
pub fn nacos_template() -> Vec<EnvVar> {
    [
        ("NACOS_USER", "your-nacos-user"),
        ("NACOS_PASSWORD", "your-nacos-password"),
        ("NACOS_ADDR", "http://nacos.example.invalid:8848"),
        ("NACOS_NAMESPACE_ID", "your-namespace"),
    ]
    .iter()
    .map(|(k, v)| EnvVar::new(k, v))
    .collect()
}

/// Names that probably hold a credential (import / defaults pre-mark them).
pub fn looks_secret(key: &str) -> bool {
    let up = key.to_ascii_uppercase();
    [
        "PASSWORD",
        "PASSWD",
        "SECRET",
        "TOKEN",
        "PRIVATE",
        "CREDENTIAL",
        "API_KEY",
        "APIKEY",
    ]
    .iter()
    .any(|w| up.contains(w))
}

/// `^[A-Za-z_][A-Za-z0-9_]*$`.
pub fn validate_key(key: &str) -> Result<(), String> {
    let mut chars = key.chars();
    let ok = matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    if ok {
        Ok(())
    } else if key.is_empty() {
        Err("A variable needs a name".to_string())
    } else {
        Err(format!(
            "`{key}` is not a valid name (letters, digits and _, not starting with a digit)"
        ))
    }
}

/// Names compare case-insensitively on Windows, where the OS does.
pub fn host_case_insensitive() -> bool {
    cfg!(windows)
}

fn norm(key: &str, fold: bool) -> String {
    if fold {
        key.to_ascii_uppercase()
    } else {
        key.to_string()
    }
}

/// Every key valid, none repeated within the list.
pub fn validate_list(vars: &[EnvVar], fold: bool) -> Result<(), String> {
    let mut seen = HashSet::new();
    for var in vars {
        validate_key(&var.key)?;
        if !seen.insert(norm(&var.key, fold)) {
            return Err(format!("`{}` appears more than once", var.key));
        }
    }
    Ok(())
}

/// Effective list for a launch: global first, then per-service on top (later
/// wins; a disabled entry is skipped, so a disabled service value lets the
/// global one show through). The inherited process environment is the base
/// the spawner already starts from, so it is not repeated here.
pub fn merge(global: &[EnvVar], service: &[EnvVar], fold: bool) -> Vec<Effective> {
    let mut out: Vec<Effective> = Vec::new();
    for (source, list) in [(Source::Global, global), (Source::Service, service)] {
        for var in list.iter().filter(|v| v.enabled && !v.key.is_empty()) {
            let entry = Effective {
                key: var.key.clone(),
                value: var.value.clone(),
                source,
                secret: var.secret,
                overrides_global: false,
            };
            match out
                .iter_mut()
                .find(|e| norm(&e.key, fold) == norm(&var.key, fold))
            {
                Some(slot) => {
                    let overrides = source == Source::Service && slot.source == Source::Global;
                    *slot = Effective {
                        overrides_global: overrides,
                        ..entry
                    };
                }
                None => out.push(entry),
            }
        }
    }
    out
}

/// What to hand to the process API's env parameter.
pub fn to_pairs(effective: &[Effective]) -> Vec<(String, String)> {
    effective
        .iter()
        .map(|e| (e.key.clone(), e.value.clone()))
        .collect()
}

/// Order-independent hash of an effective env, to tell a running service its
/// environment has changed (the value itself is not kept anywhere).
pub fn fingerprint(effective: &[Effective], fold: bool) -> u64 {
    let mut pairs: Vec<(String, &str)> = effective
        .iter()
        .map(|e| (norm(&e.key, fold), e.value.as_str()))
        .collect();
    pairs.sort();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    pairs.hash(&mut hasher);
    hasher.finish()
}

/// Result of [`parse_dotenv`].
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Parsed {
    pub vars: Vec<EnvVar>,
    /// 1-based line numbers that were not `KEY=VALUE` with a valid name.
    pub skipped: Vec<usize>,
}

/// `.env` / `KEY=VALUE` text: blank lines and `#` comments are skipped, an
/// `export ` prefix is tolerated, values may be `"double"` (with `\n \t \" \\`
/// escapes) or `'single'` quoted; an unquoted value ends at ` #`. A repeated
/// key keeps the last value.
pub fn parse_dotenv(text: &str) -> Parsed {
    let mut parsed = Parsed::default();
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = match line.strip_prefix("export") {
            Some(rest) if rest.starts_with(char::is_whitespace) => rest.trim_start(),
            _ => line,
        };
        let Some((key, value)) = line.split_once('=') else {
            parsed.skipped.push(i + 1);
            continue;
        };
        let key = key.trim();
        if validate_key(key).is_err() {
            parsed.skipped.push(i + 1);
            continue;
        }
        let value = parse_value(value.trim());
        match parsed.vars.iter_mut().find(|v| v.key == key) {
            Some(existing) => existing.value = value,
            None => parsed.vars.push(EnvVar::new(key, &value)),
        }
    }
    parsed
}

fn parse_value(raw: &str) -> String {
    let mut chars = raw.chars();
    match chars.next() {
        Some('"') => {
            let mut out = String::new();
            let mut escaped = false;
            for c in chars {
                if escaped {
                    out.push(match c {
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        other => other,
                    });
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == '"' {
                    return out;
                } else {
                    out.push(c);
                }
            }
            out // unterminated: keep what was typed
        }
        Some('\'') => {
            let body = &raw[1..];
            body.find('\'').map_or(body, |end| &body[..end]).to_string()
        }
        _ => {
            let end = raw
                .char_indices()
                .find(|&(i, c)| c == '#' && raw[..i].ends_with(char::is_whitespace))
                .map_or(raw.len(), |(i, _)| i);
            raw[..end].trim_end().to_string()
        }
    }
}

/// Names used as `${NAME}` (no `:default`) in `text`. Only env-style names
/// (`[A-Za-z_][A-Za-z0-9_]*`): `${server.port}` is a Spring property, not an
/// environment variable. Whole-line `#` comments are ignored. No YAML parsing.
pub fn placeholders_without_default(text: &str) -> Vec<String> {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(r"\$\{([A-Za-z_][A-Za-z0-9_]*)(:[^}]*)?\}").expect("static regex")
    });
    let mut out: Vec<String> = Vec::new();
    for line in text.lines().filter(|l| !l.trim_start().starts_with('#')) {
        for cap in re.captures_iter(line) {
            if cap.get(2).is_none() && !out.iter().any(|n| n == &cap[1]) {
                out.push(cap[1].to_string());
            }
        }
    }
    out
}

/// How a needed placeholder is (not) covered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provided {
    /// Neither the service config nor Isengard's environment has it.
    Nowhere,
    /// Only Isengard's own environment has it — not the service config.
    InheritedOnly,
}

/// A placeholder a service needs that the service config does not provide.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missing {
    pub name: String,
    /// File name, e.g. `bootstrap.yml`.
    pub file: String,
    pub provided: Provided,
}

/// Read-only scan of `<module>/src/main/resources/bootstrap*.yml|yaml` for
/// placeholders that are not in `effective` (the service config). Each is
/// [`Provided::InheritedOnly`] when `inherited(name)` (the process environment)
/// has it, else [`Provided::Nowhere`]; inheritance does not count as provided.
pub fn missing_placeholders(
    module: &Path,
    effective: &[Effective],
    fold: bool,
    inherited: impl Fn(&str) -> bool,
) -> Vec<Missing> {
    let dir = module.join("src/main/resources");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut files: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("bootstrap") && (n.ends_with(".yml") || n.ends_with(".yaml")))
        .collect();
    files.sort();
    let provided: HashSet<String> = effective.iter().map(|e| norm(&e.key, fold)).collect();
    let mut out: Vec<Missing> = Vec::new();
    for file in files {
        let Ok(text) = std::fs::read_to_string(dir.join(&file)) else {
            continue;
        };
        for name in placeholders_without_default(&text) {
            if !provided.contains(&norm(&name, fold)) {
                let provided = if inherited(&name) {
                    Provided::InheritedOnly
                } else {
                    Provided::Nowhere
                };
                out.push(Missing {
                    name,
                    file: file.clone(),
                    provided,
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn var(key: &str, value: &str, enabled: bool) -> EnvVar {
        EnvVar {
            key: key.into(),
            value: value.into(),
            enabled,
            secret: false,
        }
    }

    #[test]
    fn service_value_overrides_global_and_says_so() {
        let global = [var("A", "g", true), var("B", "g", true)];
        let service = [var("B", "s", true), var("C", "s", true)];
        let m = merge(&global, &service, false);
        let get = |k: &str| m.iter().find(|e| e.key == k).unwrap();
        assert_eq!(
            (get("A").value.as_str(), get("A").source),
            ("g", Source::Global)
        );
        assert_eq!(
            (get("B").value.as_str(), get("B").source),
            ("s", Source::Service)
        );
        assert!(get("B").overrides_global && !get("C").overrides_global);
        assert_eq!(m.len(), 3);
    }

    #[test]
    fn disabled_entries_are_left_out_and_let_global_show_through() {
        let global = [var("A", "g", true), var("B", "g", false)];
        let service = [var("A", "s", false)];
        let m = merge(&global, &service, false);
        assert_eq!(to_pairs(&m), vec![("A".to_string(), "g".to_string())]);
    }

    #[test]
    fn windows_names_are_case_insensitive() {
        let m = merge(&[var("Path", "g", true)], &[var("PATH", "s", true)], true);
        assert_eq!(to_pairs(&m), vec![("PATH".to_string(), "s".to_string())]);
        let m = merge(&[var("Path", "g", true)], &[var("PATH", "s", true)], false);
        assert_eq!(m.len(), 2);
        assert!(validate_list(&[var("a", "", true), var("A", "", true)], true).is_err());
        assert!(validate_list(&[var("a", "", true), var("A", "", true)], false).is_ok());
    }

    #[test]
    fn fingerprint_changes_with_values_not_order() {
        let a = merge(&[var("A", "1", true), var("B", "2", true)], &[], false);
        let b = merge(&[var("B", "2", true), var("A", "1", true)], &[], false);
        let c = merge(&[var("A", "1", true), var("B", "3", true)], &[], false);
        assert_eq!(fingerprint(&a, false), fingerprint(&b, false));
        assert_ne!(fingerprint(&a, false), fingerprint(&c, false));
    }

    #[test]
    fn key_validation() {
        for ok in ["A", "_x", "NACOS_ADDR", "a1_B2"] {
            assert!(validate_key(ok).is_ok(), "{ok}");
        }
        for bad in ["", "1A", "A-B", "A B", "A=B", "é", "A.B"] {
            assert!(validate_key(bad).is_err(), "{bad}");
        }
        assert!(validate_list(&[var("A", "", true), var("B", "", true)], false).is_ok());
        let err = validate_list(&[var("A", "", true), var("A", "x", false)], false).unwrap_err();
        assert!(err.contains("more than once"), "{err}");
        assert!(validate_list(&[var("9", "", true)], false).is_err());
    }

    #[test]
    fn values_may_hold_equals_colon_slash_and_spaces() {
        let p = parse_dotenv("URL=http://h:30099/a?b=c d\n");
        assert_eq!(p.vars[0].value, "http://h:30099/a?b=c d");
    }

    #[test]
    fn dotenv_import_handles_comments_export_and_quotes() {
        let text = "\u{feff}# nacos\n\n\
            export NACOS_USER=your-nacos-user\n\
            NACOS_PASSWORD = \"p@ss word=1\"   # trailing\n\
            NACOS_ADDR='http://h:30099'\n\
            NACOS_NAMESPACE_ID=your-namespace # ns\n\
            MULTI=\"a\\nb \\\"q\\\"\"\n\
            exported=1\n\
            EMPTY=\n\
            not a line\n\
            1BAD=x\n\
            NACOS_USER=changed\n";
        let p = parse_dotenv(text);
        let got: Vec<(&str, &str)> = p
            .vars
            .iter()
            .map(|v| (v.key.as_str(), v.value.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                ("NACOS_USER", "changed"),
                ("NACOS_PASSWORD", "p@ss word=1"),
                ("NACOS_ADDR", "http://h:30099"),
                ("NACOS_NAMESPACE_ID", "your-namespace"),
                ("MULTI", "a\nb \"q\""),
                ("exported", "1"),
                ("EMPTY", ""),
            ]
        );
        assert_eq!(p.skipped, vec![10, 11]);
        assert!(p.vars[1].secret && !p.vars[0].secret);
    }

    #[test]
    fn secrets_are_masked_in_debug_output() {
        let mut v = EnvVar::new("NACOS_PASSWORD", "hunter2");
        assert!(v.secret);
        assert!(!format!("{v:?}").contains("hunter2"));
        v.secret = false;
        assert!(format!("{v:?}").contains("hunter2"));
        let e = merge(&[EnvVar::new("API_TOKEN", "tok123")], &[], false);
        assert!(!format!("{e:?}").contains("tok123"));
    }

    #[test]
    fn placeholders_with_a_default_or_a_dot_are_not_needed() {
        let yml = "\
spring:
  cloud:
    nacos:
      server-addr: ${NACOS_ADDR}
      username: ${NACOS_USER:nacos}
      password: ${NACOS_PASSWORD}${NACOS_PASSWORD}
      namespace: ${NACOS_NAMESPACE_ID:}
  # old: ${COMMENTED}
  port: ${server.port}
  both: ${A_1} ${B}
";
        assert_eq!(
            placeholders_without_default(yml),
            vec!["NACOS_ADDR", "NACOS_PASSWORD", "A_1", "B"]
        );
    }

    #[test]
    fn scan_names_the_variable_and_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let res = dir.path().join("src/main/resources");
        std::fs::create_dir_all(&res).unwrap();
        std::fs::write(
            res.join("bootstrap.yml"),
            "a: ${NACOS_ADDR}\nb: ${NACOS_USER}\n",
        )
        .unwrap();
        std::fs::write(res.join("bootstrap-dev.yml"), "c: ${OTHER}\n").unwrap();
        std::fs::write(res.join("application.yml"), "d: ${IGNORED}\n").unwrap();
        let eff = merge(&[var("NACOS_USER", "n", true)], &[], false);
        let missing = missing_placeholders(dir.path(), &eff, false, |n| n == "OTHER");
        let m = |name: &str, file: &str, provided| Missing {
            name: name.into(),
            file: file.into(),
            provided,
        };
        // OTHER exists only in the process environment: reported, not "provided".
        assert_eq!(
            missing,
            vec![
                m("OTHER", "bootstrap-dev.yml", Provided::InheritedOnly),
                m("NACOS_ADDR", "bootstrap.yml", Provided::Nowhere),
            ]
        );
        // A disabled variable is not provided by the config.
        let eff = merge(&[var("NACOS_ADDR", "x", false)], &[], false);
        let missing = missing_placeholders(dir.path(), &eff, false, |_| true);
        assert_eq!(missing.len(), 3);
        assert!(
            missing
                .iter()
                .all(|x| x.provided == Provided::InheritedOnly)
        );
        let missing = missing_placeholders(dir.path(), &eff, false, |_| false);
        assert_eq!(missing.len(), 3);
        assert!(missing.iter().all(|x| x.provided == Provided::Nowhere));
        assert!(missing_placeholders(&dir.path().join("none"), &eff, false, |_| false).is_empty());
    }

    #[test]
    fn template_seeds_the_four_nacos_variables_with_placeholders() {
        let d = nacos_template();
        let keys: Vec<&str> = d.iter().map(|v| v.key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "NACOS_USER",
                "NACOS_PASSWORD",
                "NACOS_ADDR",
                "NACOS_NAMESPACE_ID"
            ]
        );
        assert_eq!(d[2].value, "http://nacos.example.invalid:8848");
        assert!(d[1].secret && !d[0].secret);
        assert!(
            d.iter()
                .all(|v| v.value.starts_with("your-") || v.value.contains(".invalid"))
        );
        assert!(validate_list(&d, false).is_ok());
    }
}
