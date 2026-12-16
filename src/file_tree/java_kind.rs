//! Which kind of type a `.java` file declares, so the tree can show IntelliJ-style
//! class / interface / enum / record / annotation / exception icons instead of one
//! Java glyph. Reads the head of the file (cached by mtime + size).

use std::collections::HashMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JavaKind {
    Class,
    Interface,
    Enum,
    Record,
    Annotation,
    Exception,
}

impl JavaKind {
    pub fn icon_name(self) -> &'static str {
        match self {
            Self::Class => "java-class",
            Self::Interface => "java-interface",
            Self::Enum => "java-enum",
            Self::Record => "java-record",
            Self::Annotation => "java-annotation",
            Self::Exception => "java-exception",
        }
    }
}

const HEAD_BYTES: u64 = 16 * 1024;

type Stamp = (Option<SystemTime>, u64);
type Cache = HashMap<PathBuf, (Stamp, Option<JavaKind>, Instant)>;

/// A cached kind is trusted this long without looking at the file again; the
/// tree asks for every visible row on every repaint.
const RECHECK_AFTER: Duration = Duration::from_secs(2);

/// Kind of the first type declared in `path`, `None` when it can't be read or
/// has no declaration (e.g. `package-info.java`).
pub fn java_kind(path: &Path) -> Option<JavaKind> {
    static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(|| Mutex::new(HashMap::new()));

    if let Some((_, kind, seen)) = CACHE.lock().ok()?.get(path)
        && seen.elapsed() < RECHECK_AFTER
    {
        return *kind;
    }
    let meta = std::fs::metadata(path).ok()?;
    let stamp = (meta.modified().ok(), meta.len());
    if let Some((s, kind, seen)) = CACHE.lock().ok()?.get_mut(path)
        && *s == stamp
    {
        *seen = Instant::now();
        return *kind;
    }

    let mut buf = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(HEAD_BYTES)
        .read_to_end(&mut buf)
        .ok()?;
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let kind = classify(&String::from_utf8_lossy(&buf), stem);
    CACHE
        .lock()
        .ok()?
        .insert(path.to_owned(), (stamp, kind, Instant::now()));
    kind
}

fn is_throwable_name(name: &str) -> bool {
    name.ends_with("Exception") || name.ends_with("Error") || name == "Throwable"
}

/// Tokens of `src` outside comments and string / char literals.
fn tokens(src: &str) -> Vec<String> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i < b.len() && !(b[i] == b'*' && b.get(i + 1) == Some(&b'/')) {
                    i += 1;
                }
                i += 2;
            }
            q @ (b'"' | b'\'') => {
                i += 1;
                while i < b.len() && b[i] != q {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                i += 1;
            }
            c if c.is_ascii_alphabetic() || c == b'_' || c == b'$' => {
                let start = i;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'$')
                {
                    i += 1;
                }
                out.push(src[start..i].to_owned());
            }
            c if c.is_ascii_whitespace() => i += 1,
            c => {
                out.push((c as char).to_string());
                i += 1;
            }
        }
    }
    out
}

fn classify(src: &str, stem: &str) -> Option<JavaKind> {
    let toks = tokens(src);
    let mut depth = 0i32;
    let mut in_header = false; // inside `package …;` / `import …;`
    for (i, t) in toks.iter().enumerate() {
        match t.as_str() {
            "(" => depth += 1,
            ")" => depth -= 1,
            ";" => in_header = false,
            "package" | "import" if depth == 0 => in_header = true,
            _ if in_header || depth > 0 => {}
            "{" => return None, // body before any declaration keyword
            kw @ ("class" | "interface" | "enum" | "record") => {
                let after_dot = i > 0 && toks[i - 1] == ".";
                let named = toks.get(i + 1).is_some_and(|n| {
                    n.chars()
                        .next()
                        .is_some_and(|c| c.is_alphabetic() || c == '_')
                });
                if after_dot || !named {
                    continue;
                }
                return Some(match kw {
                    "interface" if i > 0 && toks[i - 1] == "@" => JavaKind::Annotation,
                    "interface" => JavaKind::Interface,
                    "enum" => JavaKind::Enum,
                    "record" => JavaKind::Record,
                    _ => {
                        let extends = toks[i + 2..]
                            .iter()
                            .take_while(|t| t.as_str() != "{")
                            .skip_while(|t| t.as_str() != "extends")
                            .nth(1);
                        if extends.is_some_and(|e| is_throwable_name(e)) || is_throwable_name(stem)
                        {
                            JavaKind::Exception
                        } else {
                            JavaKind::Class
                        }
                    }
                });
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(src: &str, stem: &str) -> Option<JavaKind> {
        classify(src, stem)
    }

    #[test]
    fn detects_each_kind() {
        let pre = "package a.b;\nimport java.util.record;\n/* class X */ // enum Y\n";
        assert_eq!(
            k(&format!("{pre}public class Foo {{}}"), "Foo"),
            Some(JavaKind::Class)
        );
        assert_eq!(
            k(&format!("{pre}public interface Foo {{}}"), "Foo"),
            Some(JavaKind::Interface)
        );
        assert_eq!(
            k(&format!("{pre}public enum Foo {{A}}"), "Foo"),
            Some(JavaKind::Enum)
        );
        assert_eq!(
            k(&format!("{pre}public record Foo(int a) {{}}"), "Foo"),
            Some(JavaKind::Record)
        );
        assert_eq!(
            k(
                &format!(
                    "{pre}@Retention(RetentionPolicy.RUNTIME)\n@Target(Foo.class)\npublic @interface Foo {{}}"
                ),
                "Foo"
            ),
            Some(JavaKind::Annotation)
        );
        assert_eq!(
            k(
                &format!("{pre}@Table(name=\"class x\")\npublic class Foo {{}}"),
                "Foo"
            ),
            Some(JavaKind::Class)
        );
        assert_eq!(
            k(
                &format!("{pre}public class Foo extends RuntimeException {{}}"),
                "Foo"
            ),
            Some(JavaKind::Exception)
        );
        assert_eq!(
            k(
                &format!("{pre}public class GlobalException extends Base<X> {{}}"),
                "GlobalException"
            ),
            Some(JavaKind::Exception)
        );
        assert_eq!(k("package a;", "package-info"), None);
    }
}
