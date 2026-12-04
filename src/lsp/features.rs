//! Does jdtls, as we launch it, do the everyday editor jobs on a real Maven
//! project? Completion, hover, go-to-definition across modules, references,
//! rename, format, organize imports, diagnostics on edit, workspace symbols.
//! Ignored by default (needs jdtls installed, a JDK 21+ and ~a minute).
//!
//! ```text
//! cargo test -- --ignored --nocapture jdtls_features
//! ISENGARD_JAVA_PROJECT=/path/to/maven/project cargo test -- --ignored --nocapture jdtls_features
//! ```
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{Value, json};

use super::baseline::{DEFAULT_PROJECT, Report, copy_project, handle, java_files};
use super::client::LspClient;
use super::host::initialize_params;
use super::java::{self, JavaLaunch};
use super::registry;
use super::uri::path_to_uri;
use crate::config::LspSettings;
use crate::editor::language::Language;

struct Session {
    root: PathBuf,
    client: Arc<LspClient>,
    report: Arc<Mutex<Report>>,
    versions: Mutex<HashMap<PathBuf, i64>>,
}

impl Session {
    fn start(project: &Path) -> Self {
        let root = std::env::temp_dir()
            .join("isengard-jdtls-features")
            .join(project.file_name().unwrap());
        copy_project(project, &root);
        let jdks = crate::jdk::scan(&[]);
        let lombok = crate::java_tasks::uses_lombok(std::slice::from_ref(&root))
            .then(java::find_lombok)
            .flatten();
        let launch = JavaLaunch::from_jdks(&jdks, jdks.first(), None)
            .expect("a JDK 21+ must be installed")
            .with_lombok(lombok);
        let mut spec = registry::resolve(Language::Java, &LspSettings::default()).unwrap();
        launch.apply(&mut spec, &root, super::install::is_app_local("jdtls"));
        let mut init = initialize_params(std::slice::from_ref(&root), &spec.command).unwrap();
        init.initialization_options = Some(launch.init_options());
        let report = Arc::new(Mutex::new(Report {
            start: Some(Instant::now()),
            ..Default::default()
        }));
        let (client, incoming) = LspClient::start(&spec, init).expect("jdtls must start");
        let client = Arc::new(client);
        let folders = json!([{ "uri": path_to_uri(&root).unwrap(), "name": "root" }]);
        {
            let (client, report) = (client.clone(), report.clone());
            std::thread::spawn(move || {
                while let Ok(msg) = incoming.recv() {
                    handle(&client, &report, &folders, msg);
                }
            });
        }
        let deadline = Instant::now() + Duration::from_secs(10 * 60);
        while !report.lock().unwrap().ready && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(250));
        }
        assert!(report.lock().unwrap().ready, "jdtls never became ready");
        Self {
            root,
            client,
            report,
            versions: Mutex::new(HashMap::new()),
        }
    }

    fn uri(&self, path: &Path) -> String {
        path_to_uri(path).unwrap().to_string()
    }

    fn open(&self, path: &Path, text: &str) {
        self.versions.lock().unwrap().insert(path.to_path_buf(), 1);
        self.client
            .notify(
                "textDocument/didOpen",
                json!({ "textDocument": {
                    "uri": self.uri(path), "languageId": "java", "version": 1, "text": text } }),
            )
            .unwrap();
    }

    fn change(&self, path: &Path, text: &str) {
        let mut versions = self.versions.lock().unwrap();
        let v = versions.entry(path.to_path_buf()).or_insert(1);
        *v += 1;
        self.client
            .notify(
                "textDocument/didChange",
                json!({
                    "textDocument": { "uri": self.uri(path), "version": *v },
                    "contentChanges": [{ "text": text }],
                }),
            )
            .unwrap();
    }

    fn request(&self, method: &str, params: Value) -> Result<Value, String> {
        self.client
            .request_raw(method, params)
            .map_err(|e| format!("{e:#}").lines().next().unwrap_or("").to_string())
    }

    fn at(&self, path: &Path, line: usize, col: usize) -> Value {
        json!({ "textDocument": { "uri": self.uri(path) },
                "position": { "line": line, "character": col } })
    }

    /// Wait for the diagnostics list of `path` to satisfy `ok`.
    fn diagnostics_where(
        &self,
        path: &Path,
        timeout: Duration,
        ok: impl Fn(&[(u64, u64, String)]) -> bool,
    ) -> Option<Vec<(u64, u64, String)>> {
        let key = self.uri(path);
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if let Some(list) = self.report.lock().unwrap().diagnostics.get(&key)
                && ok(list)
            {
                return Some(list.clone());
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        None
    }
}

/// `(line, utf-16 column)` of a byte offset.
fn position_of(text: &str, offset: usize) -> (usize, usize) {
    let before = &text[..offset];
    let line = before.matches('\n').count();
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    (line, text[line_start..offset].encode_utf16().count())
}

/// Byte offset of `(line, utf-16 column)`.
fn offset_at(text: &str, line: usize, col: usize) -> usize {
    let mut start = 0;
    for _ in 0..line {
        start += text[start..]
            .find('\n')
            .map_or(text.len() - start, |i| i + 1);
    }
    let mut units = 0;
    for (i, ch) in text[start..].char_indices() {
        if units >= col {
            return start + i;
        }
        units += ch.len_utf16();
    }
    text.len()
}

/// Apply LSP `TextEdit`s (any order, non-overlapping) to `text`.
fn apply_edits(text: &str, edits: &[Value]) -> String {
    let mut spans: Vec<(usize, usize, String)> = edits
        .iter()
        .map(|e| {
            let p = |v: &Value| {
                offset_at(
                    text,
                    v["line"].as_u64().unwrap() as usize,
                    v["character"].as_u64().unwrap() as usize,
                )
            };
            (
                p(&e["range"]["start"]),
                p(&e["range"]["end"]),
                e["newText"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect();
    spans.sort_by_key(|s| std::cmp::Reverse(s.0));
    let mut out = text.to_string();
    for (a, b, new) in spans {
        out.replace_range(a..b, &new);
    }
    out
}

/// The edits of a `WorkspaceEdit` for one file.
fn edits_for(edit: &Value, uri: &str) -> Vec<Value> {
    let mut out: Vec<Value> = edit["changes"][uri].as_array().cloned().unwrap_or_default();
    if let Some(docs) = edit["documentChanges"].as_array() {
        for d in docs.iter().filter(|d| d["textDocument"]["uri"] == uri) {
            out.extend(d["edits"].as_array().cloned().unwrap_or_default());
        }
    }
    out
}

/// Nearest ancestor with a `pom.xml`.
fn module_of(path: &Path) -> PathBuf {
    path.ancestors()
        .skip(1)
        .find(|d| d.join("pom.xml").is_file())
        .unwrap_or(Path::new("/"))
        .to_path_buf()
}

fn location_path(value: &Value) -> Option<String> {
    let loc = match value {
        Value::Array(a) => a.first()?,
        other => other,
    };
    let uri = loc["uri"].as_str().or_else(|| loc["targetUri"].as_str())?;
    Some(uri.trim_start_matches("file://").to_string())
}

#[derive(Default)]
struct Results {
    rows: Vec<(String, bool, String)>,
}

impl Results {
    fn check(&mut self, name: &str, started: Instant, outcome: Result<String, String>) {
        let ms = started.elapsed().as_millis();
        let (ok, detail) = match outcome {
            Ok(d) => (true, d),
            Err(d) => (false, d),
        };
        eprintln!(
            "{} {name:<34} {ms:>6} ms  {detail}",
            if ok { "PASS" } else { "FAIL" }
        );
        self.rows.push((name.to_string(), ok, detail));
    }
}

#[test]
#[ignore]
fn jdtls_features_on_a_real_maven_project() {
    let project = std::env::var_os("ISENGARD_JAVA_PROJECT")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::home_dir().unwrap().join(DEFAULT_PROJECT));
    if !project.join("pom.xml").is_file() {
        eprintln!("skipping: no Maven project at {}", project.display());
        return;
    }
    let s = Session::start(&project);
    let files = java_files(&s.root);
    let by_stem: HashMap<String, PathBuf> = files
        .iter()
        .filter_map(|p| Some((p.file_stem()?.to_string_lossy().into_owned(), p.clone())))
        .collect();
    let mut results = Results::default();
    eprintln!(
        "\n=== features on {} ({} java files) ===",
        s.root.display(),
        files.len()
    );

    // --- an import that crosses module boundaries ---------------------------
    let import = Regex::new(r"(?m)^import\s+(co\.istad[\w.]*\.(\w+));").unwrap();
    let mut cross = None;
    'search: for file in &files {
        let Ok(text) = std::fs::read_to_string(file) else {
            continue;
        };
        for cap in import.captures_iter(&text) {
            let name = &cap[2];
            if let Some(target) = by_stem.get(name)
                && module_of(target) != module_of(file)
                && !text.contains(&format!("class {name}"))
            {
                let m = cap.get(2).unwrap();
                cross = Some((
                    file.clone(),
                    text.clone(),
                    m.start(),
                    name.to_string(),
                    target.clone(),
                ));
                break 'search;
            }
        }
    }
    let (file, text, offset, name, target) = cross.expect("an import from another module");
    let (line, col) = position_of(&text, offset);
    eprintln!(
        "sample  : {} imports {name} from {}",
        file.strip_prefix(&s.root).unwrap().display(),
        module_of(&target).strip_prefix(&s.root).unwrap().display()
    );
    s.open(&file, &text);
    s.diagnostics_where(&file, Duration::from_secs(60), |_| true);

    let t = Instant::now();
    let definition = s.request("textDocument/definition", s.at(&file, line, col));
    results.check(
        "definition across modules",
        t,
        definition.and_then(|v| {
            let got = location_path(&v).ok_or("no location")?;
            if Path::new(&got) == target {
                Ok(format!(
                    "→ {}",
                    Path::new(&got).strip_prefix(&s.root).unwrap().display()
                ))
            } else {
                Err(format!("wrong target {got}"))
            }
        }),
    );

    let t = Instant::now();
    let hover = s.request("textDocument/hover", s.at(&file, line, col));
    results.check(
        "hover",
        t,
        hover.and_then(|v| {
            let text = v["contents"].to_string();
            if text.contains(&name) {
                Ok(format!("{} chars", text.len()))
            } else {
                Err(format!("no mention of {name}: {text:.80}"))
            }
        }),
    );

    // --- definition of LIBRARY types (JDK, Spring, Lombok): where does jdtls send us?
    for (needle, label) in [
        ("import java.util.List;", "JDK class"),
        (
            "import org.springframework.stereotype.Service;",
            "Spring annotation",
        ),
        (
            "import lombok.RequiredArgsConstructor;",
            "Lombok annotation",
        ),
    ] {
        let Some((f, t0, at)) = files.iter().find_map(|f| {
            let t0 = std::fs::read_to_string(f).ok()?;
            let at = t0.find(needle)?;
            Some((f.clone(), t0, at))
        }) else {
            continue;
        };
        let name_at = at + needle.rfind('.').unwrap() + 1;
        let (l, c) = position_of(&t0, name_at);
        s.open(&f, &t0);
        s.diagnostics_where(&f, Duration::from_secs(30), |_| true);
        let t = Instant::now();
        let outcome = s
            .request("textDocument/definition", s.at(&f, l, c + 1))
            .and_then(|v| {
                let loc = if v.is_array() {
                    v[0].clone()
                } else {
                    v.clone()
                };
                let uri = loc["uri"]
                    .as_str()
                    .filter(|u| u.starts_with("jdt:"))
                    .ok_or_else(|| format!("no jdt:// location, got {loc}"))?
                    .to_string();
                // The editor opens it by fetching the source like this.
                let src = s.request("java/classFileContents", json!({ "uri": uri }))?;
                let len = src.as_str().map_or(0, str::len);
                if len > 200 {
                    Ok(format!("a jdt:// source of {len} bytes"))
                } else {
                    Err(format!("classFileContents returned {len} bytes"))
                }
            });
        results.check(&format!("definition of a {label}"), t, outcome);
    }

    // --- references / workspace symbols of that class -----------------------
    let ttext = std::fs::read_to_string(&target).unwrap();
    s.open(&target, &ttext);
    let decl = ttext
        .find(&format!("class {name}"))
        .or_else(|| ttext.find(&format!("interface {name}")))
        .or_else(|| ttext.find(&format!("record {name}")))
        .or_else(|| ttext.find(&format!("enum {name}")));
    if let Some(d) = decl {
        let (l, c) = position_of(&ttext, d + ttext[d..].find(&name).unwrap());
        let t = Instant::now();
        let mut params = s.at(&target, l, c);
        params["context"] = json!({ "includeDeclaration": false });
        let refs = s.request("textDocument/references", params);
        results.check(
            "references",
            t,
            refs.and_then(|v| {
                let n = v.as_array().map_or(0, Vec::len);
                if n > 0 {
                    Ok(format!("{n} reference(s)"))
                } else {
                    Err("none".into())
                }
            }),
        );
    }
    let t = Instant::now();
    let symbols = s.request("workspace/symbol", json!({ "query": name }));
    results.check(
        "workspace symbol",
        t,
        symbols.and_then(|v| {
            let n = v.as_array().map_or(0, Vec::len);
            let found = v
                .as_array()
                .is_some_and(|a| a.iter().any(|x| x["name"] == name.as_str()));
            if found {
                Ok(format!("{n} result(s)"))
            } else {
                Err(format!("{n} results, none named {name}"))
            }
        }),
    );
    let t = Instant::now();
    let outline = s.request(
        "textDocument/documentSymbol",
        json!({ "textDocument": { "uri": s.uri(&target) } }),
    );
    results.check(
        "document symbols (outline)",
        t,
        outline.and_then(|v| {
            let n = v.as_array().map_or(0, Vec::len);
            if n > 0 {
                Ok(format!("{n} top-level"))
            } else {
                Err("empty".into())
            }
        }),
    );

    // --- completion: after `receiver.` the method that is really called -----
    let call = Regex::new(r"\b([a-z]\w*)\.([a-zA-Z]\w*)\(").unwrap();
    let completion_started = Instant::now();
    let (mut tried, mut hits) = (0, 0);
    let mut miss = String::new();
    'files: for f in files
        .iter()
        .filter(|f| f.to_string_lossy().contains("/src/main/"))
    {
        let Ok(t0) = std::fs::read_to_string(f) else {
            continue;
        };
        let candidates: Vec<_> = call
            .captures_iter(&t0)
            .filter(|c| {
                !["System", "log", "this"].contains(&&c[1])
                    && !t0[..c.get(0).unwrap().start()].ends_with('.')
            })
            .take(2)
            .map(|c| {
                (
                    c.get(1).unwrap().end() + 1,
                    c[2].to_string(),
                    c[1].to_string(),
                )
            })
            .collect();
        if candidates.is_empty() {
            continue;
        }
        s.open(f, &t0);
        s.diagnostics_where(f, Duration::from_secs(30), |_| true);
        for (off, method, recv) in candidates {
            let (l, c) = position_of(&t0, off);
            let mut params = s.at(f, l, c);
            params["context"] = json!({ "triggerKind": 2, "triggerCharacter": "." });
            let Ok(v) = s.request("textDocument/completion", params) else {
                continue;
            };
            let items = v["items"]
                .as_array()
                .or_else(|| v.as_array())
                .cloned()
                .unwrap_or_default();
            tried += 1;
            if items
                .iter()
                .any(|i| i["label"].as_str().is_some_and(|l| l.starts_with(&method)))
            {
                hits += 1;
            } else if miss.is_empty() {
                miss = format!(
                    "{recv}.{method}( in {} offered {} items",
                    f.file_name().unwrap().to_string_lossy(),
                    items.len()
                );
            }
            if tried >= 12 {
                break 'files;
            }
        }
    }
    results.check(
        "completion after `x.`",
        completion_started,
        if tried > 0 && hits * 10 >= tried * 7 {
            Ok(format!("{hits}/{tried} real calls offered"))
        } else {
            Err(format!("{hits}/{tried}; e.g. {miss}"))
        },
    );

    // --- rename: a Lombok field, a plain field, a local variable ------------
    let mut rename_cases: Vec<(&str, PathBuf, String, usize, String, usize)> = Vec::new();
    let patterns = [
        (
            "rename a Lombok field",
            r"private\s+final\s+[\w<>,.? ]+\s+(\w+)\s*;",
            true,
        ),
        (
            "rename a plain field",
            r"private\s+(?:final\s+)?[\w<>,.? ]+\s+(\w+)\s*;",
            false,
        ),
        (
            "rename a local variable",
            r"(?m)^\s+(?:final\s+)?[A-Z][\w<>,.?]*\s+(\w+)\s*=\s*[^;]+;",
            false,
        ),
    ];
    for (label, pattern, lombok) in patterns {
        let re = Regex::new(pattern).unwrap();
        'pick: for f in files
            .iter()
            .filter(|f| f.to_string_lossy().contains("/src/main/"))
        {
            let Ok(t0) = std::fs::read_to_string(f) else {
                continue;
            };
            let is_lombok = t0.contains("@RequiredArgsConstructor")
                || t0.contains("@AllArgsConstructor")
                || t0.contains("@Data")
                || t0.contains("@Value");
            if is_lombok != lombok {
                continue;
            }
            for cap in re.captures_iter(&t0) {
                let word = Regex::new(&format!(r"\b{}\b", &cap[1])).unwrap();
                let uses = word.find_iter(&t0).count();
                if uses >= 3 {
                    rename_cases.push((
                        label,
                        f.clone(),
                        t0.clone(),
                        cap.get(1).unwrap().start(),
                        cap[1].to_string(),
                        uses,
                    ));
                    break 'pick;
                }
            }
        }
    }
    for (label, f, t0, off, old, uses) in rename_cases {
        s.open(&f, &t0);
        s.diagnostics_where(&f, Duration::from_secs(30), |_| true);
        let (l, c) = position_of(&t0, off);
        let t = Instant::now();
        let mut params = s.at(&f, l, c);
        params["newName"] = json!("renamedByIsengard");
        let edit = s.request("textDocument/rename", params);
        let outcome = edit.and_then(|v| {
            // jdtls answers with ONE edit spanning first to last occurrence
            // (a minimal diff), so count nothing: apply it and compile.
            let edits = edits_for(&v, &s.uri(&f));
            if edits.is_empty() {
                return Err("no edits for this file".to_string());
            }
            let renamed = apply_edits(&t0, &edits);
            if renamed == t0 || !renamed.contains("renamedByIsengard") {
                return Err("the text did not change".to_string());
            }
            s.change(&f, &renamed);
            let clean = s.diagnostics_where(&f, Duration::from_secs(30), |d| !d.iter().any(|x| x.0 == 1));
            s.change(&f, &t0);
            match clean {
                Some(_) => Ok(format!(
                    "`{old}` ({uses} words) → {} edit(s), {} occurrence(s) of the new name, still compiles",
                    edits.len(),
                    renamed.matches("renamedByIsengard").count()
                )),
                None => Err(format!("`{old}`: the renamed file has errors")),
            }
        });
        results.check(label, t, outcome);
    }

    // --- edits: diagnostics, format, organize imports -----------------------
    let (edit_file, edit_text) = (file.clone(), text.clone());
    s.open(&edit_file, &edit_text);
    let broken = format!("{edit_text}\nint = ;\n");
    let t = Instant::now();
    s.change(&edit_file, &broken);
    let got = s.diagnostics_where(&edit_file, Duration::from_secs(30), |d| {
        d.iter().any(|x| x.0 == 1)
    });
    results.check(
        "diagnostics on a syntax error",
        t,
        got.map(|d| {
            format!(
                "{} error(s): {:.60}",
                d.iter().filter(|x| x.0 == 1).count(),
                d.iter()
                    .find(|x| x.0 == 1)
                    .map(|x| x.2.clone())
                    .unwrap_or_default()
            )
        })
        .ok_or_else(|| "no error reported".to_string()),
    );
    let t = Instant::now();
    s.change(&edit_file, &edit_text);
    let cleared = s.diagnostics_where(&edit_file, Duration::from_secs(30), |d| {
        !d.iter().any(|x| x.0 == 1)
    });
    results.check(
        "diagnostics clear after the fix",
        t,
        cleared
            .map(|_| "clean again".to_string())
            .ok_or_else(|| "still reports errors".to_string()),
    );

    // format: strip the indentation of every member line, ask jdtls to fix it
    let skewed: String = edit_text
        .lines()
        .map(|l| l.trim_start().to_string())
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    s.change(&edit_file, &skewed);
    let indent =
        crate::editor::indent::detect_indent(&edit_text).expect("the sample file is indented");
    let t = Instant::now();
    let fmt = s.request(
        "textDocument/formatting",
        json!({
            "textDocument": { "uri": s.uri(&edit_file) },
            // What the editor sends: the file's own detected indentation.
        "options": { "tabSize": indent.tab_size, "insertSpaces": !indent.hard_tabs },
        }),
    );
    results.check(
        "format document",
        t,
        fmt.and_then(|v| {
            let edits = v.as_array().cloned().unwrap_or_default();
            if edits.is_empty() {
                return Err("no edits for unindented code".to_string());
            }
            // Apply them: the original indentation should come back (style
            // differences such as line wrapping are fine, most lines match).
            let formatted = apply_edits(&skewed, &edits);
            let (a, b): (Vec<&str>, Vec<&str>) =
                (edit_text.lines().collect(), formatted.lines().collect());
            let same = a.iter().zip(&b).filter(|(x, y)| x == y).count();
            let pct = same * 100 / a.len().max(1);
            if pct >= 85 {
                Ok(format!(
                    "{} edit(s); {pct}% of lines identical to the original",
                    edits.len()
                ))
            } else {
                Err(format!(
                    "{} edit(s) but only {pct}% of lines match the original",
                    edits.len()
                ))
            }
        }),
    );

    // organize imports: an unused import must be offered for removal
    let with_unused = edit_text.replacen('\n', "\nimport java.util.Date;\n", 1);
    s.change(&edit_file, &with_unused);
    s.diagnostics_where(&edit_file, Duration::from_secs(20), |_| true);
    let t = Instant::now();
    let mut params = s.at(&edit_file, 0, 0);
    params = json!({
        "textDocument": params["textDocument"],
        "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } },
        "context": { "diagnostics": [], "only": ["source.organizeImports"] },
    });
    let actions = s.request("textDocument/codeAction", params);
    results.check(
        "organize imports (code action)",
        t,
        actions.and_then(|v| {
            let found = v.as_array().and_then(|a| {
                a.iter()
                    .find(|x| {
                        x["kind"]
                            .as_str()
                            .is_some_and(|k| k.starts_with("source.organizeImports"))
                    })
                    .cloned()
            });
            found
                .map(|a| format!("`{}`", a["title"].as_str().unwrap_or("")))
                .ok_or_else(|| format!("no action in {v:.100}"))
        }),
    );

    // quick fix: a subclass without the super constructor must offer one, but
    // only when the request carries the diagnostic (what the editor now sends)
    let package = Regex::new(r"(?m)^package\s+[\w.]+;")
        .unwrap()
        .find(&edit_text)
        .map_or(String::new(), |m| format!("{}\n\n", m.as_str()));
    let dir = edit_file.parent().unwrap();
    let base_text = format!("{package}public class QfBase {{\n    public QfBase(int a) {{}}\n}}\n");
    std::fs::write(dir.join("QfBase.java"), &base_text).unwrap();
    s.open(&dir.join("QfBase.java"), &base_text);
    let sub_path = dir.join("QfSub.java");
    let sub_text = format!("{package}public class QfSub extends QfBase {{\n}}\n");
    std::fs::write(&sub_path, &sub_text).unwrap();
    s.open(&sub_path, &sub_text);
    s.diagnostics_where(&sub_path, Duration::from_secs(30), |d| !d.is_empty());
    let diagnostics = s
        .report
        .lock()
        .unwrap()
        .raw_diagnostics
        .get(&s.uri(&sub_path))
        .cloned()
        .unwrap_or_default();
    let line = sub_text
        .lines()
        .position(|l| l.contains("class QfSub"))
        .unwrap();
    // What the editor sends: the whole problem line, wherever the cursor is.
    let line_len = sub_text.lines().nth(line).unwrap().len();
    let range = json!({ "start": { "line": line, "character": 0 },
                        "end": { "line": line, "character": line_len } });
    let titles = |with: &[Value]| -> Result<Vec<String>, String> {
        let v = s.request(
            "textDocument/codeAction",
            json!({ "textDocument": { "uri": s.uri(&sub_path) }, "range": range,
                    "context": { "diagnostics": with } }),
        )?;
        Ok(v.as_array()
            .map(|a| {
                a.iter()
                    .map(|x| x["title"].as_str().unwrap_or("").to_string())
                    .collect()
            })
            .unwrap_or_default())
    };
    // jdtls hands out actions as handles into one request; any didChange (hover and
    // completion send one) voids them, so resolving needs a fresh request first.
    let params = json!({ "textDocument": { "uri": s.uri(&sub_path) }, "range": range,
                         "context": { "diagnostics": diagnostics } });
    let t = Instant::now();
    let old = s
        .request("textDocument/codeAction", params.clone())
        .unwrap();
    let ctor = |v: &Value| {
        v.as_array()
            .and_then(|a| {
                a.iter().find(|x| {
                    x["title"]
                        .as_str()
                        .is_some_and(|t| t.contains("constructor"))
                })
            })
            .cloned()
    };
    s.change(&sub_path, &sub_text);
    std::thread::sleep(Duration::from_millis(1500));
    let stale = s
        .request("codeAction/resolve", ctor(&old).unwrap())
        .map(|r| r.get("edit").is_some());
    let fresh = s
        .request("textDocument/codeAction", params)
        .and_then(|v| s.request("codeAction/resolve", ctor(&v).unwrap()))
        .map(|r| r.get("edit").is_some());
    results.check(
        "stale code action handle",
        t,
        match (stale, fresh) {
            (Ok(stale), Ok(true)) => Ok(format!(
                "stale handle resolves: {stale}; a fresh request does"
            )),
            other => Err(format!("{other:?}")),
        },
    );
    let without = titles(&[]).unwrap_or_default();
    eprintln!("without diagnostics: {without:?}");
    results.check(
        "quick fix (needs the diagnostic)",
        t,
        titles(&diagnostics).and_then(|with| {
            eprintln!("with diagnostics:    {with:?}");
            if with.iter().any(|t| t.contains("constructor")) {
                Ok(format!("{} action(s), incl. a constructor fix", with.len()))
            } else {
                Err(format!("no constructor fix in {with:?}"))
            }
        }),
    );

    // the same, with the superclass in another module (the real-world case)
    if let Some(uce) = by_stem.get("UsernameConflictException") {
        let text = std::fs::read_to_string(uce).unwrap();
        s.open(uce, &text);
        s.diagnostics_where(uce, Duration::from_secs(60), |d| !d.is_empty());
        let diags = s
            .report
            .lock()
            .unwrap()
            .raw_diagnostics
            .get(&s.uri(uce))
            .cloned()
            .unwrap_or_default();
        let line = text
            .lines()
            .position(|l| l.contains("class UsernameConflictException"))
            .unwrap();
        let len = text.lines().nth(line).unwrap().len();
        let range = json!({ "start": { "line": line, "character": 0 }, "end": { "line": line, "character": len } });
        let t = Instant::now();
        let outcome = s
            .request(
                "textDocument/codeAction",
                json!({ "textDocument": { "uri": s.uri(uce) }, "range": range,
                        "context": { "diagnostics": diags } }),
            )
            .and_then(|v| {
                let all = v.as_array().cloned().unwrap_or_default();
                eprintln!(
                    "CROSS {}",
                    all.iter()
                        .map(|a| a["title"].to_string())
                        .collect::<Vec<_>>()
                        .join(" | ")
                );
                let ctor = all
                    .iter()
                    .find(|a| {
                        a["title"]
                            .as_str()
                            .is_some_and(|t| t.contains("constructor"))
                    })
                    .cloned()
                    .ok_or("no constructor fix")?;
                let resolved = s.request("codeAction/resolve", ctor)?;
                eprintln!("CROSS resolved: {resolved}");
                if resolved.get("edit").is_some() || resolved.get("command").is_some() {
                    Ok("resolved with an edit".to_string())
                } else {
                    Err("resolve returned neither edit nor command".to_string())
                }
            });
        results.check("quick fix across modules (resolve)", t, outcome);

        // our own "add no-args constructor to the superclass" needs the super's file
        let t = Instant::now();
        let class_line = text.lines().nth(line).unwrap();
        let message = diags
            .iter()
            .find_map(|d| {
                d["message"]
                    .as_str()
                    .filter(|m| super::super_ctor::missing_super_ctor(m).is_some())
            })
            .unwrap_or("")
            .to_string();
        let outcome = (|| {
            let name = super::super_ctor::missing_super_ctor(&message)
                .ok_or("no super ctor diagnostic")?;
            let (_, col) =
                super::super_ctor::extends_target(class_line, name).ok_or("no extends")?;
            let def = s.request(
                "textDocument/definition",
                json!({ "textDocument": { "uri": s.uri(uce) },
                        "position": { "line": line, "character": col } }),
            )?;
            let uri = def[0]["uri"]
                .as_str()
                .or(def["uri"].as_str())
                .or(def[0]["targetUri"].as_str())
                .ok_or("no location")?;
            let path = uri.strip_prefix("file://").ok_or("not a file")?;
            let super_text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
            let (pos, new_text) =
                super::super_ctor::no_args_edit(&super_text, name, "  ").ok_or("no class decl")?;
            Ok(format!(
                "{name} in {} → insert at {}:{} {:?}",
                path.rsplit('/').next().unwrap(),
                pos.line,
                pos.character,
                new_text
            ))
        })();
        results.check("add no-args ctor to superclass (edit)", t, outcome);
    }

    let failed: Vec<_> = results.rows.iter().filter(|r| !r.1).collect();
    eprintln!(
        "\n{} of {} checks passed",
        results.rows.len() - failed.len(),
        results.rows.len()
    );
    s.client.shutdown();
    let _ = std::fs::remove_dir_all(java::data_dir(&s.root));
    let _ = std::fs::remove_dir_all(s.root.parent().unwrap());
    assert!(
        failed.is_empty(),
        "failed: {:?}",
        failed.iter().map(|r| &r.0).collect::<Vec<_>>()
    );
}
