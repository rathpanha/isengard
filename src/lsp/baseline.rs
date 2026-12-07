//! Ground truth for Java support: run our exact jdtls launch against a real
//! Maven project and report what happens. Ignored by default — it needs jdtls
//! installed (status-bar LSP list → Install), a JDK 21+, and a few minutes.
//!
//! ```text
//! cargo test -- --ignored --nocapture jdtls_baseline
//! ISENGARD_JAVA_PROJECT=/path/to/maven/project cargo test -- --ignored --nocapture jdtls_baseline
//! ```
//!
//! The project is copied to `/tmp` first (without `target`, `.git`,
//! `node_modules`), so the original is never touched.
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::client::{Incoming, LspClient};
use super::host::initialize_params;
use super::java::{self, JavaLaunch};
use super::registry;
use super::uri::path_to_uri;
use crate::config::LspSettings;
use crate::editor::language::Language;

pub(super) const DEFAULT_PROJECT: &str = "hell/extreme-jobs/java-learning/e-commerce-system";
const READY_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const DIAGNOSTICS_TIMEOUT: Duration = Duration::from_secs(120);

/// What the server told us, with timestamps (seconds since `initialize`).
#[derive(Default)]
pub(super) struct Report {
    pub(super) start: Option<Instant>,
    pub(super) timeline: Vec<(f64, String)>,
    pub(super) ready: bool,
    /// uri → (severity, line, message)
    pub(super) diagnostics: HashMap<String, Vec<(u64, u64, String)>>,
    /// uri → diagnostics exactly as the server sent them (quick fixes need `code` / `data`).
    pub(super) raw_diagnostics: HashMap<String, Vec<Value>>,
    pub(super) progress_titles: BTreeSet<String>,
    pub(super) methods: BTreeSet<String>,
    /// The status bar's view of `language/status`, fed with the real reports.
    pub(super) host: super::progress::ProgressBoard,
    /// What the status bar would have shown, in order (deduplicated).
    pub(super) shown: Vec<String>,
}

impl Report {
    fn log(&mut self, text: impl Into<String>) {
        let t = self.start.map_or(0.0, |s| s.elapsed().as_secs_f64());
        let text = text.into();
        eprintln!("[{t:7.1}s] {text}");
        self.timeline.push((t, text));
    }
}

pub(super) fn copy_project(src: &Path, dst: &Path) {
    let _ = std::fs::remove_dir_all(dst);
    std::fs::create_dir_all(dst.parent().unwrap()).unwrap();
    let status = std::process::Command::new("rsync")
        .args(["-a", "--exclude", "target", "--exclude", ".git"])
        .args(["--exclude", "node_modules"])
        .arg(format!("{}/", src.display()))
        .arg(dst)
        .status()
        .expect("rsync");
    assert!(status.success(), "rsync failed");
}

pub(super) fn java_files(root: &Path) -> Vec<PathBuf> {
    ignore::WalkBuilder::new(root)
        .hidden(true)
        .require_git(false)
        .filter_entry(|e| e.file_name() != "target")
        .build()
        .flatten()
        .map(|e| e.into_path())
        .filter(|p| p.extension().is_some_and(|e| e == "java"))
        .collect()
}

/// Eclipse metadata jdtls may write into the project (what would pollute a repo).
fn eclipse_files(root: &Path) -> BTreeSet<PathBuf> {
    let mut found = BTreeSet::new();
    let walk = ignore::WalkBuilder::new(root)
        .hidden(false)
        .git_ignore(false)
        .require_git(false)
        .filter_entry(|e| e.file_name() != "target")
        .build();
    for entry in walk.flatten() {
        let name = entry.file_name().to_string_lossy();
        if matches!(
            name.as_ref(),
            ".project" | ".classpath" | ".factorypath" | ".settings"
        ) {
            found.insert(entry.into_path());
        }
    }
    found
}

fn rss_kb(pid: u32, field: &str) -> Option<u64> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    status.lines().find_map(|l| {
        l.strip_prefix(field)?
            .trim()
            .trim_end_matches("kB")
            .trim()
            .parse()
            .ok()
    })
}

/// Server → client traffic: log it, answer what jdtls waits for.
pub(super) fn handle(client: &LspClient, report: &Mutex<Report>, folders: &Value, msg: Incoming) {
    match msg {
        Incoming::Notification { method, params } => {
            let mut r = report.lock().unwrap();
            r.methods.insert(method.clone());
            match method.as_str() {
                "language/status" => {
                    let kind = params["type"].as_str().unwrap_or("?").to_string();
                    let message = params["message"].as_str().unwrap_or("").to_string();
                    if r.host.apply("jdtls", &kind, &message, Instant::now()) {
                        let p = r.host.get("jdtls").unwrap();
                        let line = format!("{:?}: {}", p.phase, p.short());
                        if r.shown.last() != Some(&line) {
                            r.shown.push(line);
                        }
                    }
                    r.log(format!("language/status {kind}: {message}"));
                    if kind == "ServiceReady" {
                        r.ready = true;
                    }
                }
                "$/progress" => {
                    let v = &params["value"];
                    let title = v["title"].as_str().unwrap_or("").to_string();
                    if !title.is_empty() {
                        r.progress_titles.insert(title.clone());
                    }
                    if v["kind"] != "report"
                        || v["percentage"].as_u64().is_some_and(|p| p % 25 == 0)
                    {
                        let kind = v["kind"].as_str().unwrap_or("?");
                        let msg = v["message"].as_str().unwrap_or("");
                        r.log(format!(
                            "$/progress {kind} {title} {msg} {}",
                            v["percentage"]
                        ));
                    }
                }
                "language/progressReport" => {
                    let task = params["task"].as_str().unwrap_or("");
                    let sub = params["subTask"].as_str().unwrap_or("");
                    r.log(format!("progressReport {task} · {sub}"));
                }
                "textDocument/publishDiagnostics" => {
                    let uri = params["uri"].as_str().unwrap_or("").to_string();
                    let list = params["diagnostics"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .map(|d| {
                                    (
                                        d["severity"].as_u64().unwrap_or(0),
                                        d["range"]["start"]["line"].as_u64().unwrap_or(0),
                                        d["message"].as_str().unwrap_or("").to_string(),
                                    )
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    r.raw_diagnostics.insert(
                        uri.clone(),
                        params["diagnostics"]
                            .as_array()
                            .cloned()
                            .unwrap_or_default(),
                    );
                    r.diagnostics.insert(uri, list);
                }
                "language/actionableNotification" => {
                    r.log(format!(
                        "actionableNotification: {} {}",
                        params["severity"], params["message"]
                    ));
                }
                "window/logMessage" | "window/showMessage" => {
                    let text = params["message"].as_str().unwrap_or("");
                    if params["type"].as_u64().is_some_and(|t| t <= 2) {
                        r.log(format!("{method}: {text}"));
                    }
                }
                _ => {}
            }
        }
        Incoming::ServerRequest { id, method, params } => {
            report
                .lock()
                .unwrap()
                .methods
                .insert(format!("(request) {method}"));
            let result = match method.as_str() {
                "workspace/configuration" => {
                    let n = params["items"].as_array().map_or(1, Vec::len);
                    json!(vec![json!({}); n])
                }
                "workspace/workspaceFolders" => folders.clone(),
                "workspace/applyEdit" => json!({ "applied": true }),
                "client/registerCapability"
                | "client/unregisterCapability"
                | "window/workDoneProgress/create" => Value::Null,
                _ => {
                    let _ = client.respond_error(id, &format!("Method Not Found: {method}"));
                    return;
                }
            };
            let _ = client.respond(id, result);
        }
    }
}

#[test]
#[ignore]
fn jdtls_baseline_on_a_real_maven_project() {
    let project = std::env::var_os("ISENGARD_JAVA_PROJECT")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::home_dir().unwrap().join(DEFAULT_PROJECT));
    if !project.join("pom.xml").is_file() {
        eprintln!("skipping: no Maven project at {}", project.display());
        return;
    }
    let root = std::env::temp_dir()
        .join("isengard-jdtls-baseline")
        .join(project.file_name().unwrap());
    copy_project(&project, &root);
    let before = eclipse_files(&root);

    let jdks = crate::jdk::scan(&[]);
    let xmx = std::env::var("ISENGARD_JDTLS_XMX").ok();
    let lombok = crate::java_tasks::uses_lombok(std::slice::from_ref(&root))
        .then(java::find_lombok)
        .flatten();
    let launch = JavaLaunch::from_jdks(&jdks, jdks.first(), xmx.as_deref())
        .expect("a JDK 21+ must be installed")
        .with_lombok(lombok.clone())
        .with_maven(
            std::env::var_os("ISENGARD_MAVEN_SETTINGS").map(PathBuf::from),
            std::env::var_os("ISENGARD_MAVEN_REPO").map(PathBuf::from),
        );
    let mut spec = registry::resolve(Language::Java, &LspSettings::default()).unwrap();
    launch.apply(&mut spec, &root, super::install::is_app_local("jdtls"));
    let mut init = initialize_params(std::slice::from_ref(&root), &spec.command).unwrap();
    let mut options = launch.init_options();
    if std::env::var_os("ISENGARD_BASELINE_INTERACTIVE").is_some() {
        options["settings"]["java"]["configuration"]["updateBuildConfiguration"] =
            json!("interactive");
    }
    init.initialization_options = Some(options);

    eprintln!("project : {}", root.display());
    eprintln!(
        "server  : JDK {} ({})",
        jdks[0].major,
        launch.server_home.display()
    );
    eprintln!("heap    : -Xmx{}", launch.xmx);
    eprintln!("lombok  : {lombok:?}");
    let report = Arc::new(Mutex::new(Report {
        start: Some(Instant::now()),
        ..Default::default()
    }));
    let (client, incoming) = LspClient::start(&spec, init).expect("jdtls must start");
    report.lock().unwrap().log("initialize answered");
    let client = Arc::new(client);
    let pid = client.pid().unwrap();

    let folders = json!([{ "uri": path_to_uri(&root).unwrap(), "name": "root" }]);
    {
        let (client, report) = (client.clone(), report.clone());
        std::thread::spawn(move || {
            while let Ok(msg) = incoming.recv() {
                handle(&client, &report, &folders, msg);
            }
        });
    }

    // 1. import
    let deadline = Instant::now() + READY_TIMEOUT;
    while !report.lock().unwrap().ready && Instant::now() < deadline && client.is_alive() {
        std::thread::sleep(Duration::from_millis(500));
    }
    let ready = report.lock().unwrap().ready;
    let imported_in = report.lock().unwrap().start.unwrap().elapsed();
    let rss_ready = rss_kb(pid, "VmRSS:").unwrap_or(0);
    eprintln!(
        "\n=== import: ready={ready} after {:.0}s, jdtls RSS {} MB ===",
        imported_in.as_secs_f64(),
        rss_ready / 1024
    );

    // 2. Lombok / MapStruct samples
    let files = java_files(&root);
    let pick = |markers: &[&str], n: usize| -> Vec<(PathBuf, String)> {
        files
            .iter()
            .filter_map(|p| {
                let text = std::fs::read_to_string(p).ok()?;
                markers
                    .iter()
                    .any(|m| text.contains(m))
                    .then_some((p.clone(), text))
            })
            .take(n)
            .collect()
    };
    let groups = [
        (
            "lombok",
            pick(
                &["@Slf4j", "@RequiredArgsConstructor", "@Builder", "@Data"],
                4,
            ),
        ),
        // Callers of generated members: `.builder()`, `log.…`, getters of @Data.
        (
            "lombok user",
            pick(&[".builder()", "log.info(", "log.error("], 4),
        ),
        ("mapstruct", pick(&["@Mapper("], 3)),
        ("mapper user", pick(&["Mapper mapper", "Mapper;"], 3)),
    ];
    let mut opened: Vec<(&str, PathBuf)> = Vec::new();
    for (label, samples) in &groups {
        for (path, text) in samples {
            let uri = path_to_uri(path).unwrap();
            let _ = client.notify(
                "textDocument/didOpen",
                json!({ "textDocument": { "uri": uri, "languageId": "java", "version": 1, "text": text } }),
            );
            opened.push((label, path.clone()));
        }
    }
    let wait_until = Instant::now() + DIAGNOSTICS_TIMEOUT;
    while Instant::now() < wait_until {
        let r = report.lock().unwrap();
        let all = opened.iter().all(|(_, p)| {
            r.diagnostics
                .contains_key(&path_to_uri(p).unwrap().to_string())
        });
        drop(r);
        if all {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    eprintln!("\n=== diagnostics on {} sampled files ===", opened.len());
    let mut error_files = 0;
    {
        let r = report.lock().unwrap();
        for (label, path) in &opened {
            let key = path_to_uri(path).unwrap().to_string();
            let rel = path
                .strip_prefix(&root)
                .unwrap_or(path)
                .display()
                .to_string();
            match r.diagnostics.get(&key) {
                None => eprintln!("[{label}] {rel}: (no diagnostics published)"),
                Some(list) => {
                    let errors: Vec<_> = list.iter().filter(|d| d.0 == 1).collect();
                    if !errors.is_empty() {
                        error_files += 1;
                    }
                    eprintln!(
                        "[{label}] {rel}: {} error(s), {} other",
                        errors.len(),
                        list.len() - errors.len()
                    );
                    for (_, line, msg) in errors.iter().take(3) {
                        eprintln!("      line {}: {msg}", line + 1);
                    }
                }
            }
        }
    }

    // 3. reload: add a dependency to a module's pom behind jdtls's back and see
    // whether the module's classpath picks it up. Two ways to tell jdtls:
    // the file-watch notification the editor sends, and the explicit command.
    let leaf = crate::java_tasks::build_files(std::slice::from_ref(&root))
        .into_iter()
        .filter(|p| p.parent() != Some(root.as_path()))
        .find(|p| {
            p.parent().unwrap().join("src/main/java").is_dir()
                && std::fs::read_to_string(p).is_ok_and(|t| t.contains("</dependencies>"))
        })
        .expect("a leaf module pom");
    let source = java_files(leaf.parent().unwrap().join("src/main/java").as_path())
        .into_iter()
        .next()
        .expect("a source file in the module");
    let source_uri = path_to_uri(&source).unwrap();
    let classpath = |client: &LspClient| -> Vec<String> {
        let result = client
            .request_raw(
                "workspace/executeCommand",
                json!({
                    "command": "java.project.getClasspaths",
                    "arguments": [source_uri.to_string(), "{\"scope\":\"runtime\"}"],
                }),
            )
            .map_err(|e| {
                eprintln!(
                    "getClasspaths failed: {}",
                    format!("{e:#}").lines().next().unwrap_or("")
                )
            })
            .unwrap_or(Value::Null);
        result["classpaths"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };
    let has_lang3 = |cp: &[String]| cp.iter().any(|e| e.contains("commons-lang3"));
    eprintln!(
        "\n=== reload: {} ===",
        leaf.strip_prefix(&root).unwrap().display()
    );
    let mut commands = client.execute_commands();
    commands.sort();
    eprintln!("executeCommand commands: {commands:?}");
    let before_cp = classpath(&client);
    eprintln!(
        "classpath before: {} entries, commons-lang3: {}",
        before_cp.len(),
        has_lang3(&before_cp)
    );
    let original_pom = std::fs::read_to_string(&leaf).unwrap();
    let text = original_pom.replacen(
        "</dependencies>",
        "<dependency><groupId>org.apache.commons</groupId><artifactId>commons-lang3</artifactId><version>3.8.1</version></dependency></dependencies>",
        1,
    );
    std::fs::write(&leaf, text).unwrap();

    let wait_for = |label: &str, want_lang3: bool| -> bool {
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            std::thread::sleep(Duration::from_secs(1));
            if has_lang3(&classpath(&client)) == want_lang3 {
                eprintln!(
                    "{label}: classpath now {} commons-lang3",
                    if want_lang3 { "has" } else { "lacks" }
                );
                return true;
            }
        }
        eprintln!("{label}: classpath did NOT change within 30s");
        false
    };
    // A. automatic: the editor forwards the file change.
    for params in
        super::watched::watched_files_params(&[(leaf.clone(), super::watched::FILE_CHANGED)])
    {
        client
            .notify("workspace/didChangeWatchedFiles", params)
            .unwrap();
    }
    let by_watch = wait_for("didChangeWatchedFiles", true);

    // B. manual "Reload project": no file notification, just `java.project.import`.
    std::fs::write(&leaf, &original_pom).unwrap();
    let imported = client.request_raw(
        "workspace/executeCommand",
        json!({ "command": "java.project.import", "arguments": [] }),
    );
    eprintln!("java.project.import → {:?}", imported.is_ok());
    let by_import = wait_for("java.project.import", false);

    // 4. footprint
    let hwm = rss_kb(pid, "VmHWM:").unwrap_or(0);
    let after = eclipse_files(&root);
    let created: Vec<_> = after.difference(&before).collect();
    eprintln!("\n=== footprint ===");
    eprintln!("jdtls peak RSS {} MB (-Xmx{})", hwm / 1024, launch.xmx);
    eprintln!(
        "Eclipse metadata written into the project: {} path(s)",
        created.len()
    );
    for p in created.iter().take(5) {
        eprintln!("      {}", p.strip_prefix(&root).unwrap_or(p).display());
    }
    {
        let r = report.lock().unwrap();
        eprintln!("progress titles: {:?}", r.progress_titles);
        eprintln!("server → client methods: {:?}", r.methods);
    }
    eprintln!("files with errors: {error_files}/{}", opened.len());
    {
        let r = report.lock().unwrap();
        eprintln!(
            "\n=== what the status bar would show ({} states) ===",
            r.shown.len()
        );
        for line in &r.shown {
            eprintln!("  {line}");
        }
        let last = r.host.get("jdtls").expect("jdtls reported its status");
        assert_eq!(
            last.phase,
            crate::lsp::ProgressPhase::Ready,
            "the indicator must end up ready"
        );
        assert!(
            r.shown
                .iter()
                .any(|l| l.starts_with("Starting:") && l.contains('%')),
            "import progress with a percentage was shown"
        );
    }

    client.shutdown();
    let _ = std::fs::remove_dir_all(java::data_dir(&root));
    let _ = std::fs::remove_dir_all(root.parent().unwrap());
    assert!(ready, "jdtls never reported ServiceReady");
    assert!(
        by_watch,
        "jdtls did not pick up a pom change from didChangeWatchedFiles"
    );
    assert!(
        by_import,
        "java.project.import did not reload the changed pom"
    );
}

/// Real jdtls: "Add constructor" quick fix, then format-on-save the way the
/// editor does it (full-text `didChange`, then `textDocument/formatting` with
/// the editor's tab size). Prints every intermediate text.
///
/// ```text
/// cargo test -- --ignored --nocapture jdtls_baseline_generate_constructor
/// ```
#[test]
#[ignore]
fn jdtls_baseline_generate_constructor_then_format() {
    use lsp_types::request::{CodeActionRequest, CodeActionResolveRequest, Formatting};
    use lsp_types::{
        CodeActionContext, CodeActionOrCommand, CodeActionParams, DocumentFormattingParams,
        FormattingOptions, Position, Range, TextDocumentIdentifier,
    };
    let root = std::env::temp_dir().join("isengard-jdtls-format");
    let _ = std::fs::remove_dir_all(&root);
    let pkg = root.join("src/main/java/a");
    std::fs::create_dir_all(&pkg).unwrap();
    std::fs::write(
        root.join("pom.xml"),
        "<project xmlns=\"http://maven.apache.org/POM/4.0.0\"><modelVersion>4.0.0</modelVersion>\
         <groupId>x</groupId><artifactId>fmt</artifactId><version>1</version>\
         <properties><maven.compiler.source>21</maven.compiler.source>\
         <maven.compiler.target>21</maven.compiler.target>\
         <project.build.sourceEncoding>UTF-8</project.build.sourceEncoding></properties></project>",
    )
    .unwrap();
    std::fs::write(
        pkg.join("GlobalException.java"),
        "package a;\n\npublic class GlobalException extends RuntimeException {\n  public GlobalException(int status, String message) {\n    super(message);\n  }\n}\n",
    )
    .unwrap();
    let file = pkg.join("PasswordMismatchException.java");
    let original =
        "package a;\n\npublic class PasswordMismatchException extends GlobalException {\n\n}\n";
    std::fs::write(&file, original).unwrap();

    let jdks = crate::jdk::scan(&[]);
    let launch = JavaLaunch::from_jdks(&jdks, jdks.first(), None).expect("a JDK 21+");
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
    let deadline = Instant::now() + READY_TIMEOUT;
    while !report.lock().unwrap().ready && Instant::now() < deadline && client.is_alive() {
        std::thread::sleep(Duration::from_millis(500));
    }
    eprintln!("ready: {}", report.lock().unwrap().ready);

    let uri = path_to_uri(&file).unwrap();
    client
        .notify(
            "textDocument/didOpen",
            json!({"textDocument": {
                "uri": uri, "languageId": "java", "version": 1, "text": original}}),
        )
        .unwrap();
    let key = uri.to_string();
    let deadline = Instant::now() + DIAGNOSTICS_TIMEOUT;
    let diagnostics = loop {
        let found = report
            .lock()
            .unwrap()
            .raw_diagnostics
            .get(&key)
            .filter(|d| !d.is_empty())
            .cloned();
        if let Some(found) = found {
            break found;
        }
        assert!(Instant::now() < deadline, "no diagnostics for the file");
        std::thread::sleep(Duration::from_millis(300));
    };
    eprintln!("diagnostics: {diagnostics:#?}");
    let diags: Vec<lsp_types::Diagnostic> = diagnostics
        .iter()
        .filter_map(|d| serde_json::from_value(d.clone()).ok())
        .collect();
    let range = diags[0].range;
    let actions = client
        .request::<CodeActionRequest>(CodeActionParams {
            text_document: TextDocumentIdentifier { uri: uri.clone() },
            range,
            context: CodeActionContext {
                diagnostics: diags,
                ..Default::default()
            },
            work_done_progress_params: Default::default(),
            partial_result_params: Default::default(),
        })
        .unwrap()
        .unwrap_or_default();
    for a in &actions {
        if let CodeActionOrCommand::CodeAction(a) = a {
            eprintln!("action: {}", a.title);
        }
    }
    let Some(CodeActionOrCommand::CodeAction(mut action)) = actions.into_iter().find(|a| {
        matches!(a, CodeActionOrCommand::CodeAction(c) if c.title.to_lowercase().contains("constructor"))
    }) else {
        panic!("no constructor quick fix offered");
    };
    if action.edit.is_none() {
        action = client.request::<CodeActionResolveRequest>(action).unwrap();
    }
    let edit = action.edit.expect("an edit");
    eprintln!("workspace edit: {edit:#?}");
    let files = crate::lsp::workspace_edit_file_edits(&edit).unwrap();
    let (_, edits) = files
        .iter()
        .find(|(p, _)| p == &file)
        .expect("edit for the file");
    let generated = crate::lsp::apply_text_edits(original, edits);
    eprintln!("--- after the quick fix ---\n{}", show(&generated));

    // The editor sends the whole buffer, then asks for formatting.
    client
        .notify(
            "textDocument/didChange",
            json!({"textDocument": {"uri": uri, "version": 2},
                   "contentChanges": [{"text": generated}]}),
        )
        .unwrap();
    for (tab_size, insert_spaces) in [(2u32, true), (4, true)] {
        let edits = client
            .request::<Formatting>(DocumentFormattingParams {
                text_document: TextDocumentIdentifier { uri: uri.clone() },
                options: FormattingOptions {
                    tab_size,
                    insert_spaces,
                    ..Default::default()
                },
                work_done_progress_params: Default::default(),
            })
            .unwrap()
            .unwrap_or_default();
        eprintln!("--- formatting edits (tabSize {tab_size}) ---\n{edits:#?}");
        let formatted = crate::lsp::apply_text_edits(&generated, &edits);
        eprintln!(
            "--- after formatting (tabSize {tab_size}) ---\n{}",
            show(&formatted)
        );
        let _ = (Position::new(0, 0), Range::default());
    }
    client.shutdown();
}

/// The text with tabs / line ends made visible.
fn show(text: &str) -> String {
    text.replace('\t', "→   ").replace('\r', "␍")
}
