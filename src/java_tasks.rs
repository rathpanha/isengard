//! Maven / Gradle detection and the task list behind the status-bar Run menu.
//!
//! Tasks run in a terminal tab (live output, Ctrl+C to stop) through the
//! user's own login shell, so `mvn` / `gradle` resolve like they do in any
//! terminal. A project wrapper (`mvnw` / `gradlew`) always wins over a
//! system install.
use std::path::{Path, PathBuf};

use crate::config::RunOptions;
use crate::terminal::pty::{TerminalCommand, default_shell};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Maven,
    Gradle,
}

/// A workspace folder that holds a Maven or Gradle build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Build {
    pub tool: Tool,
    pub root: PathBuf,
    /// Run `./mvnw` / `./gradlew` instead of a system install.
    pub wrapper: bool,
    pub tasks: Vec<Task>,
}

/// One menu entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub label: String,
    pub args: Vec<String>,
}

fn task(label: &str, args: &[&str]) -> Task {
    Task {
        label: label.to_string(),
        args: args.iter().map(|a| (*a).to_string()).collect(),
    }
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// The build in `folder` (Maven wins when both exist).
pub fn detect(folder: &Path) -> Option<Build> {
    if folder.join("pom.xml").is_file() {
        let pom = read(&folder.join("pom.xml"));
        let mut tasks = vec![
            task("clean", &["clean"]),
            task("compile", &["compile"]),
            task("test", &["test"]),
            task("package", &["package"]),
            task("clean install", &["clean", "install"]),
        ];
        if pom.contains("spring-boot") {
            tasks.push(task("spring-boot:run", &["spring-boot:run"]));
        }
        let wrapper = folder.join(wrapper_name(Tool::Maven)).is_file();
        return Some(Build {
            tool: Tool::Maven,
            root: folder.to_path_buf(),
            wrapper,
            tasks,
        });
    }
    let gradle_file = [
        "build.gradle",
        "build.gradle.kts",
        "settings.gradle",
        "settings.gradle.kts",
    ]
    .into_iter()
    .map(|n| folder.join(n))
    .find(|p| p.is_file())?;
    let script = format!(
        "{}{}",
        read(&folder.join("build.gradle")),
        read(&folder.join("build.gradle.kts"))
    );
    let mut tasks = vec![
        task("clean", &["clean"]),
        task("build", &["build"]),
        task("test", &["test"]),
    ];
    if script.contains("org.springframework.boot") {
        tasks.push(task("bootRun", &["bootRun"]));
    } else if script.contains("application") {
        tasks.push(task("run", &["run"]));
    }
    let wrapper = folder.join(wrapper_name(Tool::Gradle)).is_file();
    let _ = gradle_file;
    Some(Build {
        tool: Tool::Gradle,
        root: folder.to_path_buf(),
        wrapper,
        tasks,
    })
}

/// Every workspace folder that has a build.
pub fn detect_all(folders: &[PathBuf]) -> Vec<Build> {
    folders.iter().filter_map(|f| detect(f)).collect()
}

/// The two Maven options Isengard lets the user set per workspace.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MavenOptions {
    /// `mvn -s <file>` (and jdtls' user settings).
    pub settings: Option<PathBuf>,
    /// `mvn -Dmaven.repo.local=<dir>` (and the same property for jdtls).
    pub repo: Option<PathBuf>,
}

impl MavenOptions {
    /// Command-line switches, already quoted for the shell.
    fn args(&self) -> Vec<String> {
        let quote = |s: String| {
            if cfg!(windows) {
                format!("\"{s}\"")
            } else {
                sh_quote(&s)
            }
        };
        let mut out = Vec::new();
        if let Some(file) = &self.settings {
            out.push("-s".to_string());
            out.push(quote(file.to_string_lossy().into_owned()));
        }
        if let Some(dir) = &self.repo {
            out.push(quote(format!("-Dmaven.repo.local={}", dir.display())));
        }
        out
    }
}

/// Text the Eclipse compiler (jdtls) puts into a class it compiled with errors:
/// the methods throw `Error("Unresolved compilation problem…")`.
const ECJ_STUB_MARKER: &[u8] = b"Unresolved compilation problem";

/// Does a `target/classes` folder under `root` hold a class jdtls compiled with
/// errors? Maven calls such classes "up to date", so a later `mvn install`
/// would package them and the service would die on start.
pub fn has_error_stubs(root: &Path) -> bool {
    let walk = ignore::WalkBuilder::new(root)
        .standard_filters(false)
        .filter_entry(|e| {
            !matches!(
                e.file_name().to_str(),
                Some(".git" | "node_modules" | "src" | ".idea")
            )
        })
        .build();
    walk.flatten().any(|entry| {
        let path = entry.path();
        path.extension().is_some_and(|e| e == "class")
            && path.components().any(|c| c.as_os_str() == "classes")
            && std::fs::read(path).is_ok_and(|bytes| {
                bytes
                    .windows(ECJ_STUB_MARKER.len())
                    .any(|w| w == ECJ_STUB_MARKER)
            })
    })
}

fn wrapper_name(tool: Tool) -> &'static str {
    match (tool, cfg!(windows)) {
        (Tool::Maven, false) => "mvnw",
        (Tool::Maven, true) => "mvnw.cmd",
        (Tool::Gradle, false) => "gradlew",
        (Tool::Gradle, true) => "gradlew.bat",
    }
}

impl Build {
    /// Tab title, e.g. `mvn clean install`.
    pub fn title(&self, task: &Task) -> String {
        let tool = match self.tool {
            Tool::Maven => "mvn",
            Tool::Gradle => "gradle",
        };
        format!("{tool} {}", task.label)
    }

    /// `mvn` / `gradle`: what must be on `PATH` when there is no wrapper.
    pub fn tool_name(&self) -> &'static str {
        match self.tool {
            Tool::Maven => "mvn",
            Tool::Gradle => "gradle",
        }
    }

    fn program(&self) -> String {
        match (self.wrapper, self.tool, cfg!(windows)) {
            (true, tool, false) => format!("./{}", wrapper_name(tool)),
            (true, tool, true) => format!(".\\{}", wrapper_name(tool)),
            (false, Tool::Maven, _) => "mvn".to_string(),
            (false, Tool::Gradle, _) => "gradle".to_string(),
        }
    }

    /// Terminal program that runs `task` with `JAVA_HOME` pointing at `jdk`.
    /// Maven also gets the user's settings file / local repository.
    pub fn command(
        &self,
        task: &Task,
        jdk: Option<&Path>,
        maven: &MavenOptions,
    ) -> TerminalCommand {
        let opts = match self.tool {
            Tool::Maven => maven.args(),
            Tool::Gradle => Vec::new(),
        };
        let mut line = self.program();
        for part in opts.iter().chain(&task.args) {
            line.push(' ');
            line.push_str(part);
        }
        shell_command(&line, jdk)
    }

    /// Build and install what the reactor modules `rels` depend on. Maven run
    /// inside one module resolves its siblings from `~/.m2` (the last
    /// `install`), so without this edits in them would be ignored.
    ///
    /// The modules in `rels` are left out: running them needs no jar, and their
    /// `package` plugins (repackaging, encryption) can be slow or fail on their
    /// own earlier output. One that another module depends on stays in. The
    /// root (`.`) stays in so the list is never empty, which Maven rejects.
    ///
    /// Only one of these may run at a time per reactor: two would write the
    /// same `target/` folders.
    pub fn reactor_install_command(
        &self,
        rels: &[&str],
        clean: bool,
        jdk: Option<&Path>,
        maven: &MavenOptions,
    ) -> TerminalCommand {
        let libraries = depended_on(&self.root, rels);
        let mut list = vec![".".to_string()];
        list.extend(rels.iter().map(|r| r.to_string()));
        list.extend(
            rels.iter()
                .filter(|r| !libraries.contains(**r))
                .map(|r| format!("!{r}")),
        );
        let clean = if clean { " clean" } else { "" };
        let line = format!(
            "{} -pl {} -am{clean} install -DskipTests",
            self.maven_line(maven),
            quote_module(&list.join(","))
        );
        shell_command(&line, jdk)
    }

    /// Run `task` for the reactor module `rel` from the reactor root, after
    /// [`Self::reactor_install_command`].
    pub fn reactor_run_command(
        &self,
        rel: &str,
        task: &Task,
        clean: bool,
        jdk: Option<&Path>,
        maven: &MavenOptions,
    ) -> TerminalCommand {
        let clean = if clean { " clean" } else { "" };
        let line = format!(
            "{} -pl {}{clean} {}",
            self.maven_line(maven),
            quote_module(rel),
            task.args.join(" ")
        );
        shell_command(&line, jdk)
    }

    fn maven_line(&self, maven: &MavenOptions) -> String {
        let mut line = self.program();
        for opt in maven.args() {
            line.push(' ');
            line.push_str(&opt);
        }
        line
    }
}

fn quote_module(s: &str) -> String {
    if cfg!(windows) {
        format!("\"{s}\"")
    } else {
        sh_quote(s)
    }
}

/// `pom` without every `<tag>…</tag>` block.
fn without_blocks(pom: &str, tag: &str) -> String {
    let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
    let mut out = String::new();
    let mut rest = pom;
    while let Some(at) = rest.find(&open) {
        out.push_str(&rest[..at]);
        match rest[at..].find(&close) {
            Some(end) => rest = &rest[at + end + close.len()..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// The text of every `<tag>…</tag>` in `pom`.
fn tag_values<'a>(pom: &'a str, tag: &str) -> Vec<&'a str> {
    let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
    let mut rest = pom;
    let mut out = Vec::new();
    while let Some(at) = rest.find(&open) {
        rest = &rest[at + open.len()..];
        let Some(end) = rest.find(&close) else {
            break;
        };
        out.push(rest[..end].trim());
        rest = &rest[end + close.len()..];
    }
    out
}

/// Which of the reactor modules `rels` some module of the reactor at `root`
/// declares as a dependency: those must be installed like any library.
fn depended_on<'a>(root: &Path, rels: &[&'a str]) -> std::collections::HashSet<&'a str> {
    fn walk(dir: &Path, depth: usize, used: &mut std::collections::HashSet<String>) {
        if depth > 8 {
            return;
        }
        let pom = read(&dir.join("pom.xml"));
        // Managed versions and plugin dependencies are not module dependencies.
        let own = without_blocks(&without_blocks(&pom, "dependencyManagement"), "build");
        for dependency in tag_values(&own, "dependency") {
            used.extend(
                tag_values(dependency, "artifactId")
                    .first()
                    .map(|a| a.to_string()),
            );
        }
        for module in tag_values(&pom, "module") {
            walk(&dir.join(module), depth + 1, used);
        }
    }
    let mut used = std::collections::HashSet::new();
    walk(root, 0, &mut used);
    rels.iter()
        .copied()
        .filter(|rel| {
            let pom = read(&root.join(rel).join("pom.xml"));
            let own = [
                "parent",
                "dependencyManagement",
                "dependencies",
                "build",
                "profiles",
            ]
            .iter()
            .fold(pom, |pom, tag| without_blocks(&pom, tag));
            tag_values(&own, "artifactId")
                .first()
                .is_some_and(|a| used.contains(*a))
        })
        .collect()
}

/// The path of `module` relative to `project`, when `project/pom.xml` reaches
/// it through its `<module>` entries (directly or through aggregator poms).
/// `None` for the project itself, a Gradle build or a folder the reactor does
/// not list.
pub fn reactor_module(project: &Path, module: &Path) -> Option<String> {
    fn walk(dir: &Path, target: &Path, depth: usize) -> bool {
        if depth > 8 {
            return false;
        }
        let pom = read(&dir.join("pom.xml"));
        let mut rest = pom.as_str();
        while let Some(at) = rest.find("<module>") {
            rest = &rest[at + "<module>".len()..];
            let Some(end) = rest.find("</module>") else {
                break;
            };
            let child = dir.join(rest[..end].trim());
            rest = &rest[end..];
            let same = |a: &Path, b: &Path| match (a.canonicalize(), b.canonicalize()) {
                (Ok(a), Ok(b)) => a == b,
                _ => a == b,
            };
            if same(&child, target) || walk(&child, target, depth + 1) {
                return true;
            }
        }
        false
    }
    if module == project || !walk(project, module, 0) {
        return None;
    }
    let rel = module.strip_prefix(project).ok()?;
    Some(rel.to_string_lossy().replace('\\', "/"))
}

/// Run `line` in the user's login shell with `JAVA_HOME` / `PATH` pointing at
/// `jdk`. The export is part of the command line (not only the env) because
/// shell rc files — sdkman, jenv — often reset `JAVA_HOME` for login shells.
fn shell_command(line: &str, jdk: Option<&Path>) -> TerminalCommand {
    if cfg!(windows) {
        let set = jdk.map_or(String::new(), |j| {
            format!(
                "set \"JAVA_HOME={0}\" && set \"PATH={0}\\bin;%PATH%\" && ",
                j.display()
            )
        });
        // Never pass the line as an argument: the PTY layer quotes it with
        // `\"`, which `cmd.exe` does not understand (`"-Dmaven.repo.local=C:\x"`
        // breaks with `\"" was unexpected at this time`). A batch file has no
        // such layer.
        let script = windows_task_script(&format!("{set}{line}"));
        return TerminalCommand {
            program: PathBuf::from(default_shell()),
            args: match script {
                Some(file) => vec!["/C".into(), file.to_string_lossy().into_owned()],
                None => vec!["/C".into(), format!("{set}{line}")],
            },
            env: Vec::new(),
        };
    }
    let export = jdk.map_or(String::new(), |j| {
        let home = sh_quote(&j.to_string_lossy());
        format!("export JAVA_HOME={home}; export PATH=\"$JAVA_HOME/bin:$PATH\"; ")
    });
    TerminalCommand {
        program: PathBuf::from(default_shell()),
        args: vec![
            "-l".into(),
            "-i".into(),
            "-c".into(),
            format!("{export}{line}"),
        ],
        env: Vec::new(),
    }
}

/// Write `line` to a throwaway `.cmd` file in the temp dir (UTF-8, so paths
/// with non-ASCII names survive). `None` when the file cannot be written.
fn windows_task_script(line: &str) -> Option<PathBuf> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let file = std::env::temp_dir().join(format!(
        "isengard-task-{}-{}.cmd",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let text = format!("@echo off\r\nchcp 65001 >nul\r\n{line}\r\n");
    std::fs::write(&file, text).ok()?;
    Some(file)
}

/// Prefix of the copies of the user's variables that survive the shell's rc
/// files (see [`apply_env`]).
const ENV_COPY: &str = "ISENGARD_ENV_";

/// Give `command` the process environment `env`. The pairs go in the spawn's
/// env (never into the command line, so values need no quoting and stay out of
/// process listings and logs). A login shell then runs the user's rc files,
/// which often `export` the same names (`NACOS_ADDR` set in `~/.bashrc`), and
/// would silently win; so on Unix a second copy of each value is passed as
/// `ISENGARD_ENV_<NAME>` and the command line starts with
/// `export NAME="$ISENGARD_ENV_NAME"` — only names (already validated as
/// identifiers), never values.
pub fn apply_env(command: &mut TerminalCommand, env: Vec<(String, String)>) {
    if !cfg!(windows)
        && let Some(line) = command.args.last_mut()
    {
        let reexport: String = env
            .iter()
            .map(|(k, _)| format!("export {k}=\"${ENV_COPY}{k}\"; "))
            .collect();
        *line = format!("{reexport}{line}");
        command.env.extend(
            env.iter()
                .map(|(k, v)| (format!("{ENV_COPY}{k}"), v.clone())),
        );
    }
    command.env.extend(env);
}

/// A runnable class found in a `.java` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MainClass {
    pub file: PathBuf,
    /// `pkg.Name` (just `Name` in the default package).
    pub qualified: String,
}

/// A `.java` file's text; bytes that are not UTF-8 (GBK / Latin-1 comments) do
/// not hide the file.
pub fn read_source(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Does `text` declare a `static void main(` in any modifier order
/// (`static public`, `final`, annotations, `main (`)?
pub fn has_main(text: &str) -> bool {
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let flat = flat.replace("main (", "main(");
    flat.match_indices("void main(").any(|(at, _)| {
        let head = &flat[..at];
        let start = head.rfind([';', '{', '}']).map_or(0, |i| i + 1);
        head[start..]
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .any(|w| w == "static")
    })
}

/// `Some` when `text` declares `public static void main(` (also Java 21+
/// instance `void main()` is not covered — it needs preview flags).
pub fn find_main(file: &Path, text: &str) -> Option<MainClass> {
    if !has_main(text) {
        return None;
    }
    let package = text.lines().find_map(|l| {
        let l = l.trim();
        let name = l.strip_prefix("package ")?.trim_end_matches(';').trim();
        (!name.is_empty()).then(|| name.to_string())
    });
    let class = file.file_stem()?.to_string_lossy().into_owned();
    let qualified = match package {
        Some(p) => format!("{p}.{class}"),
        None => class,
    };
    Some(MainClass {
        file: file.to_path_buf(),
        qualified,
    })
}

impl Build {
    /// Run a `main` class: Maven via `exec:java` (works without configuring
    /// the plugin), Gradle by compiling then launching on the class output.
    pub fn main_task(&self, main: &MainClass) -> Task {
        let class = &main.qualified;
        match self.tool {
            Tool::Maven => task(
                &format!("run {}", simple_name(class)),
                &["compile", "exec:java", &format!("-Dexec.mainClass={class}")],
            ),
            Tool::Gradle => task(
                &format!("run {}", simple_name(class)),
                &["classes", "&&", "java", "-cp", gradle_classpath(), class],
            ),
        }
    }
}

/// A class that can be started: it declares `main`. Shown in the Run menu so
/// nobody has to open the file first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Service {
    pub main: MainClass,
    /// Annotated `@SpringBootApplication`.
    pub spring: bool,
    /// Nearest folder (up to the workspace root) with a `pom.xml` / Gradle build.
    pub module: Option<PathBuf>,
    /// Outermost folder with a build (up to the workspace root): the heading
    /// the Services menu groups it under.
    pub project: PathBuf,
    /// Lives in a test source set / test module: the Services menu tucks it
    /// away in a collapsed "Tests" row.
    pub test: bool,
}

impl Service {
    pub fn name(&self) -> &str {
        simple_name(&self.main.qualified)
    }

    /// Key of the project's collapsible "Tests" row in the Services menu.
    pub fn tests_key(&self) -> String {
        format!("tests:{}", self.project.display())
    }

    /// Folder name of [`Self::project`].
    pub fn project_name(&self) -> String {
        self.project
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
    }

    /// Key shared by every instance of this service in the terminal panel.
    pub fn group_key(&self) -> String {
        format!("service:{}", self.main.file.display())
    }

    /// How to start this service: the build the command runs in, the task,
    /// and for a Maven reactor module its path from that build's root. `None`
    /// when no build holds the service.
    pub fn launch(
        &self,
        extra_instance: bool,
        opts: &RunOptions,
    ) -> Option<(Build, Task, Option<String>)> {
        let module = self.module.as_deref()?;
        let own = detect(module)?;
        // The task comes from the module's own build even in a reactor: Spring
        // Boot is declared there, often not in the root pom.
        let task = self.task_with(&own, extra_instance, opts);
        let reactor = reactor_module(&self.project, module).and_then(|rel| {
            let root = detect(&self.project)?;
            (root.tool == Tool::Maven).then_some((root, rel))
        });
        Some(match reactor {
            Some((root, rel)) => (root, task, Some(rel)),
            None => (own, task, None),
        })
    }

    /// What to run in `build` (the service's own module): Spring Boot apps use
    /// the Boot plugin, everything else Maven `exec:java` / Gradle classes.
    ///
    /// `extra_instance`: another instance next to one that already runs. A
    /// Spring Boot service then takes a free port (`--server.port=0`) —
    /// otherwise it would die on "port already in use", which defeats running
    /// several copies (replicas, pods). The port it picked shows in the menu.
    /// The task, with the user's VM options / arguments / profiles. VM
    /// options and profiles need the Spring Boot plugin (a plain `exec:java`
    /// runs inside Maven's own JVM); Gradle's `bootRun` has no VM-option switch.
    pub fn task_with(&self, build: &Build, extra_instance: bool, opts: &RunOptions) -> Task {
        let has_boot = build
            .tasks
            .iter()
            .any(|t| t.label == "spring-boot:run" || t.label == "bootRun");
        match (self.spring && has_boot, build.tool) {
            (true, Tool::Maven) => {
                let mut args = vec![
                    "spring-boot:run".to_string(),
                    format!("-Dspring-boot.run.main-class={}", self.main.qualified),
                ];
                let mut program = opts.program_args.trim().to_string();
                if extra_instance {
                    program = format!("{program} --server.port=0").trim().to_string();
                }
                if !program.is_empty() {
                    args.push(shell_quote(&format!(
                        "-Dspring-boot.run.arguments={program}"
                    )));
                }
                if !opts.vm_options.trim().is_empty() {
                    args.push(shell_quote(&format!(
                        "-Dspring-boot.run.jvmArguments={}",
                        opts.vm_options.trim()
                    )));
                }
                if !opts.profiles.trim().is_empty() {
                    args.push(format!(
                        "-Dspring-boot.run.profiles={}",
                        shell_quote(opts.profiles.trim())
                    ));
                }
                Task {
                    label: self.name().to_string(),
                    args,
                }
            }
            (true, Tool::Gradle) => {
                let mut args = vec!["bootRun".to_string()];
                let mut program = opts.program_args.trim().to_string();
                if !opts.profiles.trim().is_empty() {
                    program = format!(
                        "{program} --spring.profiles.active={}",
                        opts.profiles.trim()
                    );
                }
                if extra_instance {
                    program = format!("{program} --server.port=0");
                }
                let program = program.trim();
                if !program.is_empty() {
                    args.push(shell_quote(&format!("--args={program}")));
                }
                Task {
                    label: self.name().to_string(),
                    args,
                }
            }
            (false, _) => {
                let mut t = build.main_task(&self.main);
                if build.tool == Tool::Maven && !opts.program_args.trim().is_empty() {
                    t.args.push(shell_quote(&format!(
                        "-Dexec.args={}",
                        opts.program_args.trim()
                    )));
                }
                t.label = self.name().to_string();
                t
            }
        }
    }
}

/// Build files jdtls re-imports a project for.
const BUILD_FILE_NAMES: [&str; 5] = [
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "settings.gradle",
    "settings.gradle.kts",
];

/// Every build file under `folders` (bounded walk, skips build output).
pub fn build_files(folders: &[PathBuf]) -> Vec<PathBuf> {
    use ignore::WalkBuilder;
    const SKIP: [&str; 4] = ["target", "build", "node_modules", ".git"];
    folders
        .iter()
        .flat_map(|root| {
            WalkBuilder::new(root)
                .hidden(true)
                .require_git(false)
                .max_depth(Some(8))
                .filter_entry(|e| !SKIP.iter().any(|d| e.file_name() == *d))
                .build()
                .flatten()
                .filter(|e| {
                    e.file_name()
                        .to_str()
                        .is_some_and(|n| BUILD_FILE_NAMES.contains(&n))
                })
                .map(|e| e.into_path())
                .take(2000)
        })
        .collect()
}

/// Does any build file under `folders` mention Lombok? (jdtls then needs the
/// agent.)
pub fn uses_lombok(folders: &[PathBuf]) -> bool {
    build_files(folders)
        .iter()
        .any(|f| std::fs::read_to_string(f).is_ok_and(|t| t.contains("lombok")))
}

/// Is `path` a file jdtls wants to hear about when it changes on disk —
/// sources and the build files that decide its classpath?
pub fn is_jdtls_watched(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    path.extension().is_some_and(|e| e == "java")
        || BUILD_FILE_NAMES.contains(&name)
        || matches!(name, "gradle.properties" | "lombok.config")
}

/// Group key of a Maven / Gradle task or saved run configuration.
pub fn task_group_key(root: &Path, label: &str) -> String {
    format!("task:{}:{label}", root.display())
}

/// Nearest folder at or above `file` (not above its workspace root) holding a build.
pub fn nearest_build_dir(file: &Path, roots: &[PathBuf]) -> Option<PathBuf> {
    let root = roots
        .iter()
        .filter(|r| file.starts_with(r))
        .max_by_key(|r| r.components().count())?;
    file.ancestors()
        .skip(1)
        .take_while(|dir| dir.starts_with(root))
        .find(|dir| detect(dir).is_some())
        .map(Path::to_path_buf)
}

/// Outermost folder at or above `file` (up to its workspace root) holding a
/// build — the project a multi-module service belongs to. The workspace root
/// itself when nothing above `file` has one.
pub fn outermost_build_dir(file: &Path, roots: &[PathBuf]) -> PathBuf {
    let Some(root) = roots
        .iter()
        .filter(|r| file.starts_with(r))
        .max_by_key(|r| r.components().count())
    else {
        return file.parent().map(Path::to_path_buf).unwrap_or_default();
    };
    file.ancestors()
        .skip(1)
        .take_while(|dir| dir.starts_with(root))
        .filter(|dir| detect(dir).is_some())
        .last()
        .map_or_else(|| root.clone(), Path::to_path_buf)
}

/// Is `file` in a test source set or test module (`src/test`, `test/`,
/// `src/it`, `integrationTest`, `testFixtures`, a `*-test` module)? Only the
/// folders below its workspace root count.
pub fn is_test_source(file: &Path, roots: &[PathBuf]) -> bool {
    let rel = roots
        .iter()
        .filter_map(|r| file.strip_prefix(r).ok())
        .min_by_key(|rel| rel.components().count());
    let Some(rel) = rel else {
        return false;
    };
    let mut dirs = rel.components().collect::<Vec<_>>();
    dirs.pop();
    dirs.iter().any(|c| {
        let name = c.as_os_str().to_string_lossy().to_lowercase();
        matches!(
            name.as_str(),
            "test"
                | "tests"
                | "it"
                | "integrationtest"
                | "integration-test"
                | "integration-tests"
                | "testfixtures"
        ) || name.ends_with("-test")
            || name.ends_with("-tests")
            || name.ends_with("_test")
    })
}

/// Group by project (tests last), then Spring Boot apps first, then by name.
pub fn sort_services(services: &mut [Service]) {
    services.sort_by(|a, b| {
        a.project
            .cmp(&b.project)
            .then_with(|| a.test.cmp(&b.test))
            .then_with(|| b.spring.cmp(&a.spring))
            .then_with(|| a.name().to_lowercase().cmp(&b.name().to_lowercase()))
            .then_with(|| a.main.file.cmp(&b.main.file))
    });
}

/// Every `.java` file with a `main` under `folders` (test sources flagged
/// [`Service::test`]), grouped by project.
pub fn scan_services(folders: &[PathBuf]) -> Vec<Service> {
    use ignore::WalkBuilder;
    const ALWAYS_SKIP: [&str; 2] = [".git", "node_modules"];
    // Build output; a package folder of that name below `src` is source.
    const OUTPUT: [&str; 4] = ["target", "build", "out", "dist"];
    const MAX_BYTES: u64 = 512 * 1024;
    let mut found: Vec<Service> = Vec::new();
    for root in folders {
        let base = root.clone();
        let walk = WalkBuilder::new(root)
            .hidden(true)
            .require_git(false)
            .max_filesize(Some(MAX_BYTES))
            .filter_entry(move |e| {
                let name = e.file_name();
                if ALWAYS_SKIP.iter().any(|d| name == *d) {
                    return false;
                }
                if !OUTPUT.iter().any(|d| name == *d) {
                    return true;
                }
                e.path()
                    .strip_prefix(&base)
                    .is_ok_and(|rel| rel.components().any(|c| c.as_os_str() == "src"))
            })
            .build();
        for entry in walk.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "java")
                || !entry.file_type().is_some_and(|t| t.is_file())
            {
                continue;
            }
            let Some(text) = read_source(path) else {
                continue;
            };
            let Some(main) = find_main(path, &text) else {
                continue;
            };
            found.push(Service {
                spring: text.contains("@SpringBootApplication"),
                module: nearest_build_dir(path, folders),
                project: outermost_build_dir(path, folders),
                test: is_test_source(path, folders),
                main,
            });
        }
    }
    sort_services(&mut found);
    found.dedup_by(|a, b| a.main.file == b.main.file);
    found
}

fn gradle_classpath() -> &'static str {
    if cfg!(windows) {
        "build\\classes\\java\\main;build\\resources\\main"
    } else {
        "build/classes/java/main:build/resources/main"
    }
}

fn simple_name(qualified: &str) -> &str {
    qualified.rsplit('.').next().unwrap_or(qualified)
}

/// Terminal program for a lone `.java` file outside any build: the JDK's
/// single-file source launcher (`java File.java`, JDK 11+).
pub fn single_file_command(main: &MainClass, jdk: Option<&Path>) -> TerminalCommand {
    let file = main
        .file
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    shell_command(&format!("java {}", quote_arg(&file)), jdk)
}

fn quote_arg(arg: &str) -> String {
    if !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_alphanumeric() || "-_./:=+@%,".contains(c))
    {
        arg.to_string()
    } else if cfg!(windows) {
        format!("\"{}\"", arg.replace('"', "\\\""))
    } else {
        sh_quote(arg)
    }
}

/// Run `cmd` in a new session. An interactive shell that inherits our
/// controlling terminal fights other such shells for it, and bash then sends
/// SIGTTIN to its whole process group — which is ours, so several probes at
/// once (Start all) froze the editor. A new session has no controlling
/// terminal: no job control, and `kill(0, …)` only reaches the probe itself.
fn detach_from_terminal(cmd: &mut std::process::Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        // SAFETY: `setsid` is async-signal-safe and runs in the forked child
        // before exec; it allocates nothing.
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }
    #[cfg(not(unix))]
    let _ = cmd;
}

/// Is `program` (`mvn`, `gradle`) resolvable in the user's login shell? A
/// shell that does not answer within 5s counts as "yes" — never block a run
/// on a slow rc file.
pub fn tool_on_path(program: &str) -> bool {
    // Tests must not depend on (or wait for) the developer's login shell.
    if cfg!(test) {
        return true;
    }
    let mut cmd = crate::process::command(default_shell());
    if cfg!(windows) {
        cmd.args(["/C", &format!("where {program}")]);
    } else {
        cmd.args(["-l", "-i", "-c", &format!("command -v {program}")]);
    }
    detach_from_terminal(&mut cmd);
    let Ok(mut child) = cmd
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    else {
        return true;
    };
    for _ in 0..100 {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
            Err(_) => return true,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    true
}

/// Quote one argument for the shell the task runs in.
fn shell_quote(s: &str) -> String {
    if cfg!(windows) {
        format!("\"{s}\"")
    } else {
        sh_quote(s)
    }
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir_with(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in files {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        dir
    }

    #[test]
    fn windows_script_keeps_quotes_and_backslashes_verbatim() {
        let line =
            r#"set "JAVA_HOME=C:\jdk" && mvn "-Dmaven.repo.local=C:\New CTM\installation" compile"#;
        let file = windows_task_script(line).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        assert!(text.contains(&format!("{line}\r\n")));
        assert!(text.starts_with("@echo off\r\n"));
    }

    #[test]
    fn error_stubs_are_found_only_in_compiled_classes() {
        let dir = tempfile::tempdir().unwrap();
        let classes = dir.path().join("m/target/classes/p");
        std::fs::create_dir_all(&classes).unwrap();
        std::fs::write(classes.join("Ok.class"), b"\xca\xfe\xba\xbe fine").unwrap();
        assert!(!has_error_stubs(dir.path()));
        std::fs::write(
            classes.join("Bad.class"),
            b"\xca\xfe nUnresolved compilation problems:",
        )
        .unwrap();
        assert!(has_error_stubs(dir.path()));
    }

    fn labels(build: &Build) -> Vec<&str> {
        build.tasks.iter().map(|t| t.label.as_str()).collect()
    }

    #[test]
    fn maven_tasks_and_spring_boot_run() {
        let plain = dir_with(&[("pom.xml", "<project/>")]);
        let b = detect(plain.path()).unwrap();
        assert_eq!(b.tool, Tool::Maven);
        assert_eq!(
            labels(&b),
            ["clean", "compile", "test", "package", "clean install"]
        );

        let boot = dir_with(&[(
            "pom.xml",
            "<artifactId>spring-boot-starter-web</artifactId>",
        )]);
        assert!(labels(&detect(boot.path()).unwrap()).contains(&"spring-boot:run"));
    }

    #[test]
    fn gradle_tasks_by_plugin() {
        let boot = dir_with(&[("build.gradle", "id 'org.springframework.boot' version '3'")]);
        assert!(labels(&detect(boot.path()).unwrap()).contains(&"bootRun"));
        let app = dir_with(&[("build.gradle.kts", "plugins { application }")]);
        assert!(labels(&detect(app.path()).unwrap()).contains(&"run"));
        let bare = dir_with(&[("settings.gradle", "")]);
        assert_eq!(
            labels(&detect(bare.path()).unwrap()),
            ["clean", "build", "test"]
        );
        assert!(detect(dir_with(&[]).path()).is_none());
    }

    #[test]
    fn wrapper_wins_and_jdk_is_exported_in_the_command() {
        let dir = dir_with(&[("pom.xml", "<project/>"), (wrapper_name(Tool::Maven), "")]);
        let b = detect(dir.path()).unwrap();
        assert!(b.wrapper);
        let cmd = b.command(
            &b.tasks[4],
            Some(Path::new("/jdk 17")),
            &MavenOptions::default(),
        );
        let line = cmd.args.last().unwrap();
        if !cfg!(windows) {
            assert!(line.contains("export JAVA_HOME='/jdk 17'"));
            assert!(line.ends_with("./mvnw clean install"));
            assert_eq!(&cmd.args[..3], ["-l", "-i", "-c"]);
        }
        assert_eq!(b.title(&b.tasks[4]), "mvn clean install");
    }

    #[test]
    fn maven_gets_settings_and_local_repo_but_gradle_does_not() {
        let opts = MavenOptions {
            settings: Some(PathBuf::from("/my dir/settings.xml")),
            repo: Some(PathBuf::from("/my dir/repo")),
        };
        let dir = dir_with(&[("pom.xml", "<project/>"), (wrapper_name(Tool::Maven), "")]);
        let b = detect(dir.path()).unwrap();
        let line = b.command(&b.tasks[4], None, &opts).args.pop().unwrap();
        if !cfg!(windows) {
            assert_eq!(
                line,
                "./mvnw -s '/my dir/settings.xml' '-Dmaven.repo.local=/my dir/repo' clean install"
            );
        }
        let none = b.command(&b.tasks[4], None, &MavenOptions::default());
        assert!(none.args.last().unwrap().ends_with("mvnw clean install"));
        let gradle = dir_with(&[("build.gradle", "")]);
        let g = detect(gradle.path()).unwrap();
        let line = g.command(&g.tasks[0], None, &opts).args.pop().unwrap();
        assert!(!line.contains("settings.xml") && !line.contains("repo.local"));
    }

    #[test]
    fn single_quotes_in_jdk_path_are_escaped() {
        assert_eq!(sh_quote("/a'b"), "'/a'\\''b'");
    }

    #[test]
    fn find_main_reads_package_and_class() {
        let text = "package com.acme;\n\npublic class App {\n  public static  void\n main(String[] a) {}\n}\n";
        let m = find_main(Path::new("/p/src/App.java"), text).unwrap();
        assert_eq!(m.qualified, "com.acme.App");
        assert!(find_main(Path::new("Lib.java"), "class Lib {}").is_none());
        assert_eq!(
            find_main(
                Path::new("Main.java"),
                "class Main { static void main(String[] a){} }"
            )
            .unwrap()
            .qualified,
            "Main"
        );
    }

    #[test]
    fn has_main_accepts_modifier_orders_and_rejects_instance_main() {
        assert!(has_main(
            "class A { static public void main (String[] a) {} }"
        ));
        assert!(has_main(
            "class A { public static final void main(String[] a) {} }"
        ));
        assert!(has_main(
            "class A { @SuppressWarnings(\"x\") public static void main(String[] a) {} }"
        ));
        assert!(!has_main("class A { void main() {} }"));
        assert!(!has_main("class A { static int x; void main() {} }"));
        assert!(!has_main("class Lib {}"));
    }

    #[test]
    fn scan_finds_non_utf8_and_build_named_packages_but_not_output() {
        let tmp = tempfile::tempdir().unwrap();
        let write = |rel: &str, bytes: &[u8]| {
            let p = tmp.path().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, bytes).unwrap();
        };
        write("pom.xml", b"<project/>");
        let main = b"public class App { public static void main(String[] a) {} }";
        write("src/main/java/com/acme/build/App.java", main);
        let mut gbk = b"// \xc4\xe3\xba\xc3\n".to_vec();
        gbk.extend_from_slice(b"public class Gbk { public static void main(String[] a) {} }");
        write("src/main/java/Gbk.java", &gbk);
        write("target/classes/Out.java", main);
        let names: Vec<_> = scan_services(&[tmp.path().to_path_buf()])
            .iter()
            .map(|s| s.name().to_string())
            .collect();
        assert!(names.contains(&"App".into()) && names.contains(&"Gbk".into()));
        assert!(!names.contains(&"Out".into()));
    }

    #[test]
    fn services_are_grouped_by_outermost_project() {
        let tmp = tempfile::tempdir().unwrap();
        let write = |rel: &str, text: &str| {
            let p = tmp.path().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        let main = "public class X { public static void main(String[] a) {} }";
        write("b/pom.xml", "<modules/>");
        write("b/api/pom.xml", "<project/>");
        write("b/api/src/main/java/Zed.java", main);
        write("b/Beta.java", main);
        write("a/pom.xml", "<project/>");
        write("a/Alpha.java", main);
        let found = scan_services(&[tmp.path().to_path_buf()]);
        let seen: Vec<_> = found
            .iter()
            .map(|s| (s.project_name(), s.name().to_string()))
            .collect();
        // The module `b/api` belongs to project `b`; projects stay together.
        assert_eq!(
            seen,
            [
                ("a".into(), "Alpha".into()),
                ("b".into(), "Beta".into()),
                ("b".into(), "Zed".into()),
            ]
        );
    }

    #[test]
    fn main_task_per_tool_and_nearest_build() {
        let maven = dir_with(&[("pom.xml", "<project/>")]);
        let b = detect(maven.path()).unwrap();
        let main = MainClass {
            file: maven.path().join("A.java"),
            qualified: "p.A".into(),
        };
        let t = b.main_task(&main);
        assert_eq!(t.label, "run A");
        assert_eq!(t.args, ["compile", "exec:java", "-Dexec.mainClass=p.A"]);

        let gradle = dir_with(&[("build.gradle", "")]);
        let g = detect(gradle.path()).unwrap();
        assert!(g.main_task(&main).args.contains(&"&&".to_string()));
    }

    #[test]
    fn single_file_launcher_quotes_the_name() {
        let main = MainClass {
            file: "/p/My File.java".into(),
            qualified: "My File".into(),
        };
        let cmd = single_file_command(&main, Some(Path::new("/jdk")));
        let line = cmd.args.last().unwrap();
        if !cfg!(windows) {
            assert!(line.ends_with("java 'My File.java'"));
        }
    }

    #[test]
    fn services_are_found_per_module_with_spring_first() {
        let tmp = tempfile::tempdir().unwrap();
        let write = |rel: &str, text: &str| {
            let p = tmp.path().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        write("pom.xml", "<modules/>");
        write(
            "gateway/pom.xml",
            "<artifactId>spring-boot-starter</artifactId>",
        );
        write(
            "gateway/src/main/java/co/GatewayApplication.java",
            "package co;\n@SpringBootApplication\npublic class GatewayApplication { public static void main(String[] a) {} }",
        );
        write(
            "tools/src/main/java/Tool.java",
            "class Tool { public static void main(String[] a) {} }",
        );
        write(
            "gateway/src/test/java/co/TestMain.java",
            "class TestMain { public static void main(String[] a) {} }",
        );
        write(
            "gateway-test/src/main/java/Smoke.java",
            "class Smoke { public static void main(String[] a) {} }",
        );
        write(
            "gateway/target/classes/Gen.java",
            "class Gen { public static void main(String[] a) {} }",
        );
        write("gateway/src/main/java/co/Lib.java", "class Lib {}");

        let services = scan_services(&[tmp.path().to_path_buf()]);
        let names: Vec<_> = services
            .iter()
            .filter(|s| !s.test)
            .map(Service::name)
            .collect();
        assert_eq!(names, ["GatewayApplication", "Tool"]);
        // Test sources are kept, flagged, and sorted after the project's mains.
        let tests: Vec<_> = services
            .iter()
            .filter(|s| s.test)
            .map(Service::name)
            .collect();
        assert_eq!(tests, ["Smoke", "TestMain"]);
        assert!(services[services.len() - 1].test);
        assert!(services[0].spring);
        assert_eq!(
            services[0].module.as_deref(),
            Some(tmp.path().join("gateway").as_path())
        );
        // `tools` has no build of its own: falls back to the aggregator pom.
        assert_eq!(services[1].module.as_deref(), Some(tmp.path()));
        assert!(!is_test_source(
            &tmp.path().join("gateway/src/main/java/co/A.java"),
            &[tmp.path().to_path_buf()]
        ));

        let build = detect(services[0].module.as_ref().unwrap()).unwrap();
        let t = services[0].task_with(&build, false, &RunOptions::default());
        assert_eq!(
            t.args,
            [
                "spring-boot:run",
                "-Dspring-boot.run.main-class=co.GatewayApplication"
            ]
        );
        let root_build = detect(tmp.path()).unwrap();
        assert_eq!(
            services[1]
                .task_with(&root_build, false, &RunOptions::default())
                .args[1],
            "exec:java"
        );

        // A further instance of a Spring Boot service takes a free port.
        let more = services[0].task_with(&build, true, &RunOptions::default());
        assert_eq!(
            more.args.last().unwrap(),
            "'-Dspring-boot.run.arguments=--server.port=0'"
        );
        // Plain mains have no server port to move.
        assert_eq!(
            services[1]
                .task_with(&root_build, true, &RunOptions::default())
                .args
                .len(),
            3
        );
    }

    #[cfg(unix)]
    #[test]
    fn service_run_options_become_spring_boot_properties() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join("pom.xml"),
            "<artifactId>spring-boot-maven-plugin</artifactId>",
        )
        .unwrap();
        let build = detect(tmp.path()).unwrap();
        let service = Service {
            main: MainClass {
                file: tmp.path().join("A.java"),
                qualified: "co.A".into(),
            },
            spring: true,
            module: None,
            project: tmp.path().to_path_buf(),
            test: false,
        };
        let opts = RunOptions {
            env: Vec::new(),
            vm_options: "-Xmx512m --add-opens=java.base/java.lang=ALL-UNNAMED".into(),
            program_args: "--debug".into(),
            profiles: "dev,local".into(),
        };
        let args = service.task_with(&build, true, &opts).args;
        assert_eq!(
            &args[2..],
            [
                "'-Dspring-boot.run.arguments=--debug --server.port=0'",
                "'-Dspring-boot.run.jvmArguments=-Xmx512m --add-opens=java.base/java.lang=ALL-UNNAMED'",
                "-Dspring-boot.run.profiles='dev,local'",
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn probe_shells_get_their_own_session() {
        // A process that called `setsid` leads its own process group, so its
        // pgid equals its pid (`ps -o sid=` does not exist on macOS). Without
        // `detach_from_terminal` the child stays in our group.
        let probe = |detach: bool| -> (i32, i32) {
            let mut cmd = std::process::Command::new("sh");
            cmd.args(["-c", "echo $$ $(ps -o pgid= -p $$)"]);
            if detach {
                detach_from_terminal(&mut cmd);
            }
            let out = cmd.output().unwrap();
            let text = String::from_utf8_lossy(&out.stdout).to_string();
            let mut nums = text.split_whitespace().map(|n| n.parse::<i32>().unwrap());
            (nums.next().unwrap(), nums.next().unwrap())
        };
        let (pid, pgid) = probe(true);
        assert_eq!(
            pid, pgid,
            "must lead its own session, not share our terminal"
        );
        let (pid, pgid) = probe(false);
        assert_ne!(pid, pgid, "control: an undetached child shares our group");
    }

    #[test]
    fn lombok_is_found_in_any_module_build_file() {
        let none = dir_with(&[("pom.xml", "<project/>")]);
        assert!(!uses_lombok(&[none.path().to_path_buf()]));

        let nested = tempfile::tempdir().unwrap();
        let module = nested.path().join("svc/api");
        std::fs::create_dir_all(&module).unwrap();
        std::fs::write(nested.path().join("pom.xml"), "<project/>").unwrap();
        std::fs::write(module.join("pom.xml"), "<artifactId>lombok</artifactId>").unwrap();
        assert!(uses_lombok(&[nested.path().to_path_buf()]));

        let built = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(built.path().join("target")).unwrap();
        std::fs::write(built.path().join("target/pom.xml"), "lombok").unwrap();
        assert!(
            !uses_lombok(&[built.path().to_path_buf()]),
            "build output is skipped"
        );
    }

    #[test]
    fn build_files_and_watched_paths() {
        let dir = tempfile::tempdir().unwrap();
        let module = dir.path().join("svc/api");
        std::fs::create_dir_all(&module).unwrap();
        std::fs::create_dir_all(dir.path().join("target")).unwrap();
        std::fs::write(dir.path().join("pom.xml"), "").unwrap();
        std::fs::write(module.join("build.gradle.kts"), "").unwrap();
        std::fs::write(dir.path().join("target/pom.xml"), "").unwrap();
        let mut found = build_files(&[dir.path().to_path_buf()]);
        found.sort();
        assert_eq!(found.len(), 2, "target is skipped: {found:?}");

        assert!(is_jdtls_watched(Path::new("/p/pom.xml")));
        assert!(is_jdtls_watched(Path::new("/p/src/Main.java")));
        assert!(is_jdtls_watched(Path::new("/p/lombok.config")));
        assert!(!is_jdtls_watched(Path::new("/p/README.md")));
    }

    #[cfg(unix)]
    #[test]
    fn env_goes_in_the_spawn_env_and_the_command_line_holds_only_names() {
        let mut command = shell_command("mvn spring-boot:run", None);
        apply_env(
            &mut command,
            vec![
                ("NACOS_PASSWORD".to_string(), "p'a\"ss $x".to_string()),
                ("NACOS_ADDR".to_string(), "http://h:1".to_string()),
            ],
        );
        let line = command.args.last().unwrap();
        assert!(line.starts_with(
            "export NACOS_PASSWORD=\"$ISENGARD_ENV_NACOS_PASSWORD\"; \
             export NACOS_ADDR=\"$ISENGARD_ENV_NACOS_ADDR\"; "
        ));
        assert!(line.ends_with("mvn spring-boot:run"));
        assert!(!line.contains("p'a") && !line.contains("http://h:1"));
        let has = |k: &str, v: &str| command.env.iter().any(|(a, b)| a == k && b == v);
        assert!(has("NACOS_PASSWORD", "p'a\"ss $x"));
        assert!(has("ISENGARD_ENV_NACOS_PASSWORD", "p'a\"ss $x"));
        assert!(has("NACOS_ADDR", "http://h:1"));
    }
    #[test]
    fn reactor_module_follows_aggregators() {
        let root = tempfile::tempdir().unwrap();
        let p = root.path();
        let w = |rel: &str, body: &str| {
            std::fs::create_dir_all(p.join(rel)).unwrap();
            std::fs::write(p.join(rel).join("pom.xml"), body).unwrap();
        };
        w("", "<module>sys</module>\n<module> pub/base </module>");
        w("sys", "<module>sys-server</module>");
        w("sys/sys-server", "");
        w("pub/base", "");
        w("loose", "");
        assert_eq!(
            reactor_module(p, &p.join("sys/sys-server")).as_deref(),
            Some("sys/sys-server")
        );
        assert_eq!(
            reactor_module(p, &p.join("pub/base")).as_deref(),
            Some("pub/base")
        );
        assert_eq!(reactor_module(p, &p.join("loose")), None);
        assert_eq!(reactor_module(p, p), None);
    }

    #[test]
    fn reactor_service_uses_spring_boot_declared_only_by_its_module() {
        let dir = dir_with(&[("pom.xml", "<module>app</module>")]);
        let module = dir.path().join("app");
        std::fs::create_dir_all(&module).unwrap();
        std::fs::write(
            module.join("pom.xml"),
            "<artifactId>spring-boot-maven-plugin</artifactId>",
        )
        .unwrap();
        let service = Service {
            main: MainClass {
                file: module.join("App.java"),
                qualified: "p.App".to_string(),
            },
            spring: true,
            module: Some(module),
            project: dir.path().to_path_buf(),
            test: false,
        };
        let opts = RunOptions {
            vm_options: "-Xmx384m".to_string(),
            profiles: "dev,local".to_string(),
            ..RunOptions::default()
        };
        let (build, task, rel) = service.launch(false, &opts).unwrap();
        assert_eq!(build.root, dir.path());
        assert_eq!(rel.as_deref(), Some("app"));
        assert_eq!(task.args[0], "spring-boot:run");
        let args = task.args.join(" ");
        assert!(
            args.contains("spring-boot.run.jvmArguments=-Xmx384m"),
            "{args}"
        );
        assert!(args.contains("spring-boot.run.profiles="), "{args}");
    }

    #[cfg(not(windows))]
    #[test]
    fn reactor_commands_install_once_then_run_each_module() {
        let build = Build {
            tool: Tool::Maven,
            root: PathBuf::from("/x"),
            wrapper: false,
            tasks: Vec::new(),
        };
        let t = task("app", &["spring-boot:run"]);
        let maven = MavenOptions {
            settings: Some(PathBuf::from("/s.xml")),
            repo: None,
        };
        let line = |c: TerminalCommand| c.args.last().unwrap().clone();
        let one = line(build.reactor_install_command(&["a/app"], true, None, &maven));
        assert!(
            one.ends_with("mvn -s '/s.xml' -pl '.,a/app,!a/app' -am clean install -DskipTests"),
            "{one}"
        );
        let two = line(build.reactor_install_command(&["a", "b"], false, None, &maven));
        assert!(
            two.ends_with("mvn -s '/s.xml' -pl '.,a,b,!a,!b' -am install -DskipTests"),
            "{two}"
        );
        let run = line(build.reactor_run_command("a/app", &t, true, None, &maven));
        assert!(
            run.ends_with("mvn -s '/s.xml' -pl 'a/app' clean spring-boot:run"),
            "{run}"
        );
    }

    #[test]
    fn a_service_module_others_depend_on_is_installed_too() {
        let module = |name: &str, deps: &str| {
            format!(
                "<parent><artifactId>root</artifactId></parent>\
                 <artifactId>{name}</artifactId><dependencies>{deps}</dependencies>"
            )
        };
        let api = module(
            "web",
            "<dependency><artifactId>auth</artifactId></dependency>",
        );
        let auth = module("auth", "");
        let other = module("other", "");
        let dir = dir_with(&[
            (
                "pom.xml",
                "<artifactId>root</artifactId><dependencyManagement><dependencies>\
                 <dependency><artifactId>other</artifactId></dependency>\
                 </dependencies></dependencyManagement>\
                 <modules><module>web</module><module>auth</module><module>other</module></modules>",
            ),
            ("web/pom.xml", &api),
            ("auth/pom.xml", &auth),
            ("other/pom.xml", &other),
        ]);
        let used = depended_on(dir.path(), &["web", "auth", "other"]);
        assert_eq!(used.into_iter().collect::<Vec<_>>(), ["auth"]);
    }
}
