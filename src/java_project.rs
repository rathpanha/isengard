//! Java project structure: source roots, packages, modules, new-type
//! templates and the text refactor behind moving / renaming Java files.
//!
//! Pure file-system + string logic (no UI, no language server) so it is unit
//! tested; `app/java_project.rs` and the tree menu call into it.
use std::path::{Path, PathBuf};

use ignore::WalkBuilder;
use serde::Deserialize;

/// Whether `dir` (or a folder above it) builds with Spring Boot — gates the
/// Spring templates in the New menu.
pub fn spring_context(dir: &Path) -> bool {
    dir.ancestors().take(12).any(|d| {
        ["pom.xml", "build.gradle", "build.gradle.kts"]
            .iter()
            .any(|f| {
                std::fs::read_to_string(d.join(f)).is_ok_and(|t| {
                    t.contains("spring-boot") || t.contains("org.springframework.boot")
                })
            })
    })
}

/// What a folder is, as far as the Java tree is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirRole {
    /// Holds a `pom.xml` / `build.gradle*` (a Maven / Gradle module).
    Module,
    /// `src/main/java` (any non-test source set).
    Source,
    /// `src/test/java` (a test source set).
    TestSource,
    /// `src/main/resources`.
    Resources,
    /// `src/test/resources`.
    TestResources,
    /// A folder below a source root: a Java package.
    Package,
}

const BUILD_FILES: [&str; 4] = [
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "settings.gradle",
];
const SKIP_DIRS: [&str; 8] = [
    "target",
    "build",
    "out",
    "dist",
    "node_modules",
    ".git",
    ".gradle",
    ".idea",
];

fn name_of(path: &Path) -> &str {
    path.file_name().and_then(|n| n.to_str()).unwrap_or("")
}

/// Whether `dir` itself is a source / resource root (`src/<set>/java|resources`).
pub fn root_kind(dir: &Path) -> Option<DirRole> {
    let leaf = name_of(dir);
    if leaf != "java" && leaf != "resources" && leaf != "kotlin" {
        return None;
    }
    let set = dir.parent()?;
    if name_of(set.parent()?) != "src" {
        return None;
    }
    let test = name_of(set).to_ascii_lowercase().contains("test");
    Some(match (leaf == "resources", test) {
        (false, false) => DirRole::Source,
        (false, true) => DirRole::TestSource,
        (true, false) => DirRole::Resources,
        (true, true) => DirRole::TestResources,
    })
}

/// The Java source root containing (or equal to) `dir`, with its kind.
pub fn source_root_of(dir: &Path) -> Option<(PathBuf, DirRole)> {
    dir.ancestors().find_map(|a| match root_kind(a) {
        Some(kind @ (DirRole::Source | DirRole::TestSource)) => Some((a.to_path_buf(), kind)),
        _ => None,
    })
}

/// The package of `dir` (dotted); `""` for the source root itself, `None`
/// outside a source root.
pub fn package_of(dir: &Path) -> Option<String> {
    let (root, _) = source_root_of(dir)?;
    let rel = dir.strip_prefix(&root).ok()?;
    Some(
        rel.components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("."),
    )
}

/// Whether `dir` holds a Maven / Gradle build file.
pub fn is_module(dir: &Path) -> bool {
    BUILD_FILES.iter().any(|f| dir.join(f).is_file()) || dir.join("settings.gradle.kts").is_file()
}

/// The role to show for a folder row. Source roots are decided by name, so
/// only module detection touches the disk.
pub fn dir_role(dir: &Path) -> Option<DirRole> {
    if let Some(kind) = root_kind(dir) {
        return Some(kind);
    }
    if source_root_of(dir).is_some() {
        return Some(DirRole::Package);
    }
    is_module(dir).then_some(DirRole::Module)
}

/// `pkg.Name` of a `.java` file under a source root (`Name` when the package
/// is empty); `None` outside one.
pub fn qualified_name(file: &Path) -> Option<String> {
    let stem = file.file_stem()?.to_str()?;
    let pkg = package_of(file.parent()?)?;
    Some(if pkg.is_empty() {
        stem.to_string()
    } else {
        format!("{pkg}.{stem}")
    })
}

/// A file's path below its source root (`com/foo/Bar.java`, `/` separated).
pub fn source_relative_path(file: &Path) -> Option<String> {
    let (root, _) = source_root_of(file.parent()?)?;
    let rel = file.strip_prefix(root).ok()?;
    Some(
        rel.components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/"),
    )
}

// ---------------------------------------------------------------- names ---

const KEYWORDS: [&str; 53] = [
    "abstract",
    "assert",
    "boolean",
    "break",
    "byte",
    "case",
    "catch",
    "char",
    "class",
    "const",
    "continue",
    "default",
    "do",
    "double",
    "else",
    "enum",
    "extends",
    "final",
    "finally",
    "float",
    "for",
    "goto",
    "if",
    "implements",
    "import",
    "instanceof",
    "int",
    "interface",
    "long",
    "native",
    "new",
    "package",
    "private",
    "protected",
    "public",
    "return",
    "short",
    "static",
    "strictfp",
    "super",
    "switch",
    "synchronized",
    "this",
    "throw",
    "throws",
    "transient",
    "try",
    "void",
    "volatile",
    "while",
    "true",
    "false",
    "null",
];

fn is_ident(s: &str) -> bool {
    let mut chars = s.chars();
    chars
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_' || c == '$')
        && chars.all(|c| c.is_alphanumeric() || c == '_' || c == '$')
        && !KEYWORDS.contains(&s)
}

/// A type name, optionally prefixed by sub-packages (`sub.pkg.Name`): returns
/// the (possibly empty) package segments and the simple name.
pub fn parse_type_name(input: &str) -> Result<(Vec<String>, String), String> {
    let input = input.trim().trim_end_matches(".java");
    if input.is_empty() {
        return Err("Name is required.".into());
    }
    let mut parts: Vec<&str> = input.split('.').collect();
    let name = parts.pop().unwrap_or_default();
    for part in parts.iter().chain(std::iter::once(&name)) {
        if !is_ident(part) {
            return Err(format!("\"{part}\" is not a valid Java name."));
        }
    }
    Ok((
        parts.into_iter().map(str::to_string).collect(),
        name.to_string(),
    ))
}

/// A dotted package name (`com.foo.bar`) as path segments.
pub fn parse_package(input: &str) -> Result<Vec<String>, String> {
    let input = input.trim();
    if input.is_empty() {
        return Err("Name is required.".into());
    }
    input
        .split('.')
        .map(|seg| {
            if is_ident(seg) {
                Ok(seg.to_string())
            } else {
                Err(format!("\"{seg}\" is not a valid package name."))
            }
        })
        .collect()
}

// ------------------------------------------------------------ new types ---

/// What "New ▸ Java …" creates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum JavaKind {
    Class,
    Interface,
    Enum,
    Record,
    Annotation,
    AbstractClass,
    Exception,
    JunitTest,
    Controller,
    Service,
    Repository,
    Configuration,
    Entity,
}

impl JavaKind {
    pub const PLAIN: [JavaKind; 7] = [
        Self::Class,
        Self::Interface,
        Self::Enum,
        Self::Record,
        Self::Annotation,
        Self::AbstractClass,
        Self::Exception,
    ];
    pub const SPRING: [JavaKind; 5] = [
        Self::Controller,
        Self::Service,
        Self::Repository,
        Self::Configuration,
        Self::Entity,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Class => "Java Class",
            Self::Interface => "Interface",
            Self::Enum => "Enum",
            Self::Record => "Record",
            Self::Annotation => "Annotation",
            Self::AbstractClass => "Abstract Class",
            Self::Exception => "Exception",
            Self::JunitTest => "JUnit Test",
            Self::Controller => "Spring REST Controller",
            Self::Service => "Spring Service",
            Self::Repository => "Spring Repository",
            Self::Configuration => "Spring Configuration",
            Self::Entity => "JPA Entity",
        }
    }
}

/// Source of a new type. `package` is empty for the default package.
pub fn render_type(kind: JavaKind, package: &str, name: &str) -> String {
    let (imports, body): (&[&str], String) = match kind {
        JavaKind::Class => (&[], format!("public class {name} {{\n\n}}\n")),
        JavaKind::Interface => (&[], format!("public interface {name} {{\n\n}}\n")),
        JavaKind::Enum => (&[], format!("public enum {name} {{\n\n}}\n")),
        JavaKind::Record => (&[], format!("public record {name}() {{\n}}\n")),
        JavaKind::Annotation => (
            &[
                "java.lang.annotation.ElementType",
                "java.lang.annotation.Retention",
                "java.lang.annotation.RetentionPolicy",
                "java.lang.annotation.Target",
            ],
            format!(
                "@Target(ElementType.TYPE)\n@Retention(RetentionPolicy.RUNTIME)\npublic @interface {name} {{\n\n}}\n"
            ),
        ),
        JavaKind::AbstractClass => (&[], format!("public abstract class {name} {{\n\n}}\n")),
        JavaKind::Exception => (
            &[],
            format!(
                "public class {name} extends RuntimeException {{\n\n    public {name}(String message) {{\n        super(message);\n    }}\n}}\n"
            ),
        ),
        JavaKind::JunitTest => (
            &["org.junit.jupiter.api.Test"],
            format!("class {name} {{\n\n    @Test\n    void test() {{\n    }}\n}}\n"),
        ),
        JavaKind::Controller => (
            &["org.springframework.web.bind.annotation.RestController"],
            format!("@RestController\npublic class {name} {{\n\n}}\n"),
        ),
        JavaKind::Service => (
            &["org.springframework.stereotype.Service"],
            format!("@Service\npublic class {name} {{\n\n}}\n"),
        ),
        JavaKind::Repository => (
            &["org.springframework.stereotype.Repository"],
            format!("@Repository\npublic interface {name} {{\n\n}}\n"),
        ),
        JavaKind::Configuration => (
            &["org.springframework.context.annotation.Configuration"],
            format!("@Configuration\npublic class {name} {{\n\n}}\n"),
        ),
        JavaKind::Entity => (
            &[
                "jakarta.persistence.Entity",
                "jakarta.persistence.GeneratedValue",
                "jakarta.persistence.GenerationType",
                "jakarta.persistence.Id",
            ],
            format!(
                "@Entity\npublic class {name} {{\n\n    @Id\n    @GeneratedValue(strategy = GenerationType.IDENTITY)\n    private Long id;\n}}\n"
            ),
        ),
    };
    let mut out = String::new();
    if !package.is_empty() {
        out.push_str(&format!("package {package};\n\n"));
    }
    for import in imports {
        out.push_str(&format!("import {import};\n"));
    }
    if !imports.is_empty() {
        out.push('\n');
    }
    out.push_str(&body);
    out
}

/// Creates `<dir>/[sub/pkg/]Name.java` from the template. `typed` may be
/// `sub.pkg.Name`. Returns the new file.
pub fn create_type(dir: &Path, kind: JavaKind, typed: &str) -> Result<PathBuf, String> {
    let (sub, name) = parse_type_name(typed)?;
    let mut target = dir.to_path_buf();
    for seg in &sub {
        target.push(seg);
    }
    let file = target.join(format!("{name}.java"));
    if file.exists() {
        return Err(format!("\"{name}.java\" already exists."));
    }
    std::fs::create_dir_all(&target).map_err(|e| format!("Could not create folder: {e}"))?;
    let package = package_of(&target).unwrap_or_default();
    std::fs::write(&file, render_type(kind, &package, &name))
        .map_err(|e| format!("Could not create file: {e}"))?;
    Ok(file)
}

/// Creates the (nested) package folders `a.b.c` under `dir`; returns the deepest.
pub fn create_package(dir: &Path, typed: &str) -> Result<PathBuf, String> {
    let segments = parse_package(typed)?;
    let mut target = dir.to_path_buf();
    for seg in &segments {
        target.push(seg);
    }
    if target.exists() {
        return Err(format!("\"{}\" already exists.", segments.join(".")));
    }
    std::fs::create_dir_all(&target).map_err(|e| format!("Could not create package: {e}"))?;
    Ok(target)
}

// -------------------------------------------------------------- modules ---

/// The build tool a new module is added to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModuleTool {
    Maven,
    Gradle,
}

/// Which build file in `dir` a module would be added to.
pub fn module_tool(dir: &Path) -> Option<ModuleTool> {
    if dir.join("pom.xml").is_file() {
        Some(ModuleTool::Maven)
    } else if dir.join("settings.gradle").is_file() || dir.join("settings.gradle.kts").is_file() {
        Some(ModuleTool::Gradle)
    } else {
        None
    }
}

/// Whether a Spring Boot module can be offered for `dir` (Maven parent that
/// manages Spring Boot versions).
pub fn can_add_spring_module(dir: &Path) -> bool {
    dir.join("pom.xml").is_file()
        && std::fs::read_to_string(dir.join("pom.xml")).is_ok_and(|p| p.contains("spring-boot"))
}

/// Text between `<tag>` and `</tag>` (first match, trimmed).
fn tag_text(text: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let start = text.find(&open)? + open.len();
    let end = text[start..].find(&format!("</{tag}>"))? + start;
    Some(text[start..end].trim().to_string())
}

/// `<parent>…</parent>` span (byte range), if any.
fn parent_span(text: &str) -> Option<(usize, usize)> {
    let start = text.find("<parent>")?;
    let end = text[start..].find("</parent>")? + start + "</parent>".len();
    Some((start, end))
}

/// groupId / artifactId / version of a pom (own values, else its parent's).
pub fn pom_coordinates(pom: &str) -> Option<(String, String, String)> {
    let (own, parent) = match parent_span(pom) {
        Some((s, e)) => (format!("{}{}", &pom[..s], &pom[e..]), pom[s..e].to_string()),
        None => (pom.to_string(), String::new()),
    };
    let group = tag_text(&own, "groupId").or_else(|| tag_text(&parent, "groupId"))?;
    let artifact = tag_text(&own, "artifactId")?;
    let version = tag_text(&own, "version").or_else(|| tag_text(&parent, "version"))?;
    Some((group, artifact, version))
}

/// Registers `module` in a parent pom: `<module>` entry, plus
/// `<packaging>pom</packaging>` when the pom has none. `None` when already listed.
pub fn pom_with_module(pom: &str, module: &str) -> Option<String> {
    let entry = format!("<module>{module}</module>");
    if pom.contains(&entry) {
        return None;
    }
    let mut out = pom.to_string();
    if let Some(close) = out.find("</modules>") {
        out.insert_str(close, &format!("    {entry}\n    "));
    } else {
        let close = out.rfind("</project>")?;
        out.insert_str(
            close,
            &format!("\n    <modules>\n        {entry}\n    </modules>\n"),
        );
    }
    // A pom with modules must be `pom` packaged.
    let search_from = parent_span(&out).map_or(0, |(_, e)| e);
    let no_packaging = !out[search_from..].contains("<packaging>");
    if no_packaging && let Some(rel) = out[search_from..].find("</artifactId>") {
        let at = search_from + rel + "</artifactId>".len();
        out.insert_str(at, "\n    <packaging>pom</packaging>");
    }
    Some(out)
}

fn camel(name: &str) -> String {
    let mut out = String::new();
    let mut up = true;
    for c in name.chars() {
        if c.is_alphanumeric() {
            if up {
                out.extend(c.to_uppercase());
            } else {
                out.push(c);
            }
            up = false;
        } else {
            up = true;
        }
    }
    if out.is_empty() {
        "App".into()
    } else if out.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        format!("_{out}")
    } else {
        out
    }
}

fn package_segment(name: &str) -> String {
    let seg: String = name
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect::<String>()
        .to_lowercase();
    if seg.is_empty()
        || seg.starts_with(|c: char| c.is_ascii_digit())
        || KEYWORDS.contains(&seg.as_str())
    {
        format!("m{seg}")
    } else {
        seg
    }
}

/// Creates a Maven or Gradle sub-module `name` under `parent` (a folder with
/// a `pom.xml` / `settings.gradle*`) and registers it. `spring` (Maven only)
/// adds `spring-boot-starter` and an `Application` class. Returns the new folder.
pub fn create_module(parent: &Path, name: &str, spring: bool) -> Result<PathBuf, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Name is required.".into());
    }
    if name.contains(['/', '\\', ' ', '\0']) || name == "." || name == ".." {
        return Err("A module name cannot contain spaces or path separators.".into());
    }
    let tool = module_tool(parent)
        .ok_or("Select a folder with a pom.xml or settings.gradle to add a module to.")?;
    let dir = parent.join(name);
    if dir.exists() {
        return Err(format!("\"{name}\" already exists."));
    }
    let mut group = String::new();
    match tool {
        ModuleTool::Maven => {
            let pom_path = parent.join("pom.xml");
            let parent_pom = std::fs::read_to_string(&pom_path)
                .map_err(|e| format!("Could not read pom.xml: {e}"))?;
            let (g, a, v) = pom_coordinates(&parent_pom)
                .ok_or("The parent pom.xml needs groupId, artifactId and version.")?;
            group = g.clone();
            let updated = pom_with_module(&parent_pom, name)
                .ok_or_else(|| format!("\"{name}\" is already a module of this pom."))?;
            let deps = if spring {
                "\n    <dependencies>\n        <dependency>\n            <groupId>org.springframework.boot</groupId>\n            <artifactId>spring-boot-starter</artifactId>\n        </dependency>\n    </dependencies>\n"
            } else {
                ""
            };
            let child = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<project xmlns=\"http://maven.apache.org/POM/4.0.0\"\n         xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"\n         xsi:schemaLocation=\"http://maven.apache.org/POM/4.0.0 https://maven.apache.org/xsd/maven-4.0.0.xsd\">\n    <modelVersion>4.0.0</modelVersion>\n\n    <parent>\n        <groupId>{g}</groupId>\n        <artifactId>{a}</artifactId>\n        <version>{v}</version>\n    </parent>\n\n    <artifactId>{name}</artifactId>\n{deps}</project>\n"
            );
            std::fs::create_dir_all(&dir).map_err(|e| format!("Could not create module: {e}"))?;
            std::fs::write(dir.join("pom.xml"), child)
                .map_err(|e| format!("Could not write pom.xml: {e}"))?;
            std::fs::write(&pom_path, updated)
                .map_err(|e| format!("Could not update the parent pom.xml: {e}"))?;
        }
        ModuleTool::Gradle => {
            let kts = parent.join("settings.gradle.kts").is_file();
            let settings_path = parent.join(if kts {
                "settings.gradle.kts"
            } else {
                "settings.gradle"
            });
            let mut settings = std::fs::read_to_string(&settings_path)
                .map_err(|e| format!("Could not read the settings file: {e}"))?;
            if !settings.ends_with('\n') && !settings.is_empty() {
                settings.push('\n');
            }
            settings.push_str(&if kts {
                format!("include(\"{name}\")\n")
            } else {
                format!("include '{name}'\n")
            });
            std::fs::create_dir_all(&dir).map_err(|e| format!("Could not create module: {e}"))?;
            let (file, body) = if kts {
                (
                    "build.gradle.kts",
                    "plugins {\n    java\n}\n\nrepositories {\n    mavenCentral()\n}\n",
                )
            } else {
                (
                    "build.gradle",
                    "plugins {\n    id 'java'\n}\n\nrepositories {\n    mavenCentral()\n}\n",
                )
            };
            std::fs::write(dir.join(file), body)
                .map_err(|e| format!("Could not write {file}: {e}"))?;
            std::fs::write(&settings_path, settings)
                .map_err(|e| format!("Could not update the settings file: {e}"))?;
        }
    }
    for sub in ["src/main/java", "src/main/resources", "src/test/java"] {
        std::fs::create_dir_all(dir.join(sub))
            .map_err(|e| format!("Could not create {sub}: {e}"))?;
    }
    if spring && tool == ModuleTool::Maven {
        let package = format!("{}.{}", group, package_segment(name));
        let main_dir = dir.join("src/main/java").join(package.replace('.', "/"));
        std::fs::create_dir_all(&main_dir).map_err(|e| format!("Could not create package: {e}"))?;
        let class = format!("{}Application", camel(name));
        std::fs::write(
            main_dir.join(format!("{class}.java")),
            format!(
                "package {package};\n\nimport org.springframework.boot.SpringApplication;\nimport org.springframework.boot.autoconfigure.SpringBootApplication;\n\n@SpringBootApplication\npublic class {class} {{\n\n    public static void main(String[] args) {{\n        SpringApplication.run({class}.class, args);\n    }}\n}}\n"
            ),
        )
        .map_err(|e| format!("Could not write {class}.java: {e}"))?;
        std::fs::write(dir.join("src/main/resources/application.properties"), "")
            .map_err(|e| format!("Could not write application.properties: {e}"))?;
    }
    Ok(dir)
}

/// The Maven parent folder of `dir` (a folder with `pom.xml`) whose pom does
/// not list `dir` as a module yet — the "Add as Maven Module" case.
pub fn unlisted_maven_parent(dir: &Path) -> Option<PathBuf> {
    if !dir.join("pom.xml").is_file() {
        return None;
    }
    let parent = dir.parent()?;
    let pom = std::fs::read_to_string(parent.join("pom.xml")).ok()?;
    let name = name_of(dir);
    (!pom.contains(&format!("<module>{name}</module>"))).then(|| parent.to_path_buf())
}

/// Adds the already-existing `dir` to its parent's `<modules>`.
pub fn add_existing_module(dir: &Path) -> Result<PathBuf, String> {
    let parent = unlisted_maven_parent(dir).ok_or("This folder cannot be added as a module.")?;
    let pom_path = parent.join("pom.xml");
    let pom =
        std::fs::read_to_string(&pom_path).map_err(|e| format!("Could not read pom.xml: {e}"))?;
    let updated = pom_with_module(&pom, name_of(dir)).ok_or("Already listed in the parent pom.")?;
    std::fs::write(&pom_path, updated).map_err(|e| format!("Could not update pom.xml: {e}"))?;
    Ok(parent)
}

// ---------------------------------------------------------- new project ---

/// Creates a minimal Maven or Gradle (Groovy DSL) project `name` under
/// `location`, with a `Main` class in `<group>.<name>`. Nothing is run: the
/// files are written directly, so no `mvn` / `gradle` or network is needed.
/// `release` is the Java version to compile for. Returns the project folder.
pub fn create_project(
    location: &Path,
    name: &str,
    group: &str,
    tool: ModuleTool,
    release: u32,
) -> Result<PathBuf, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Name is required.".into());
    }
    if name.starts_with('.') || name.contains(['/', '\\', ' ', '\0', '<', '>', '&', '\'', '"']) {
        return Err("A project name cannot contain spaces or special characters.".into());
    }
    let group = group.trim();
    parse_package(group).map_err(|e| format!("Group: {e}"))?;
    if !location.is_dir() {
        return Err("The location folder does not exist.".into());
    }
    let dir = location.join(name);
    if dir.exists() && std::fs::read_dir(&dir).is_ok_and(|mut d| d.next().is_some()) {
        return Err(format!("\"{name}\" already exists and is not empty."));
    }
    let package = format!("{group}.{}", package_segment(name));
    let main_dir = dir.join("src/main/java").join(package.replace('.', "/"));
    let write = |path: PathBuf, text: String| {
        std::fs::write(&path, text).map_err(|e| {
            format!(
                "Could not write {}: {e}",
                path.file_name().map_or_else(
                    || path.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                )
            )
        })
    };
    for sub in [
        main_dir.clone(),
        dir.join("src/main/resources"),
        dir.join("src/test/java").join(package.replace('.', "/")),
    ] {
        std::fs::create_dir_all(&sub).map_err(|e| format!("Could not create folders: {e}"))?;
    }
    write(
        main_dir.join("Main.java"),
        format!(
            "package {package};\n\npublic class Main {{\n\n    public static void main(String[] args) {{\n        System.out.println(\"Hello, world!\");\n    }}\n}}\n"
        ),
    )?;
    match tool {
        ModuleTool::Maven => {
            write(
                dir.join("pom.xml"),
                format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<project xmlns=\"http://maven.apache.org/POM/4.0.0\"\n         xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"\n         xsi:schemaLocation=\"http://maven.apache.org/POM/4.0.0 https://maven.apache.org/xsd/maven-4.0.0.xsd\">\n    <modelVersion>4.0.0</modelVersion>\n\n    <groupId>{group}</groupId>\n    <artifactId>{name}</artifactId>\n    <version>0.1.0-SNAPSHOT</version>\n\n    <properties>\n        <maven.compiler.release>{release}</maven.compiler.release>\n        <project.build.sourceEncoding>UTF-8</project.build.sourceEncoding>\n    </properties>\n\n    <dependencies>\n        <dependency>\n            <groupId>org.junit.jupiter</groupId>\n            <artifactId>junit-jupiter</artifactId>\n            <version>5.11.4</version>\n            <scope>test</scope>\n        </dependency>\n    </dependencies>\n\n    <build>\n        <plugins>\n            <plugin>\n                <groupId>org.apache.maven.plugins</groupId>\n                <artifactId>maven-surefire-plugin</artifactId>\n                <version>3.5.2</version>\n            </plugin>\n        </plugins>\n    </build>\n</project>\n"
                ),
            )?;
            write(dir.join(".gitignore"), "target/\n".into())?;
        }
        ModuleTool::Gradle => {
            write(
                dir.join("settings.gradle"),
                format!("rootProject.name = '{name}'\n"),
            )?;
            write(
                dir.join("build.gradle"),
                format!(
                    "plugins {{\n    id 'java'\n    id 'application'\n}}\n\ngroup = '{group}'\nversion = '0.1.0-SNAPSHOT'\n\nrepositories {{\n    mavenCentral()\n}}\n\ndependencies {{\n    testImplementation 'org.junit.jupiter:junit-jupiter:5.11.4'\n    testRuntimeOnly 'org.junit.platform:junit-platform-launcher'\n}}\n\ntasks.withType(JavaCompile).configureEach {{\n    options.encoding = 'UTF-8'\n    options.release = {release}\n}}\n\napplication {{\n    mainClass = '{package}.Main'\n}}\n\ntest {{\n    useJUnitPlatform()\n}}\n"
                ),
            )?;
            write(dir.join(".gitignore"), "build/\n.gradle/\n".into())?;
        }
    }
    Ok(dir)
}

// ------------------------------------------------------------- refactor ---

/// One `.java` file that moved: where it was and where it is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovedFile {
    pub old: PathBuf,
    pub new: PathBuf,
}

/// The `.java` files a path move produced (`new` may be a file or folder).
pub fn moved_java_files(old: &Path, new: &Path) -> Vec<MovedFile> {
    if new.is_file() {
        return if new.extension().is_some_and(|e| e == "java") {
            vec![MovedFile {
                old: old.to_path_buf(),
                new: new.to_path_buf(),
            }]
        } else {
            vec![]
        };
    }
    WalkBuilder::new(new)
        .hidden(false)
        .git_ignore(false)
        .require_git(false)
        .build()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "java"))
        .filter_map(|e| {
            let rel = e.path().strip_prefix(new).ok()?;
            Some(MovedFile {
                old: old.join(rel),
                new: e.path().to_path_buf(),
            })
        })
        .collect()
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// Replaces whole-word `from` with `to`, optionally skipping `import` /
/// `package` lines. Qualified uses (`x.from`) also match, so a type named
/// like a field access chain is the caller's problem (case-sensitive types).
fn replace_word(text: &str, from: &str, to: &str, skip_headers: bool) -> String {
    if from == to {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let t = line.trim_start();
        if skip_headers && (t.starts_with("import ") || t.starts_with("package ")) {
            out.push_str(line);
            continue;
        }
        let mut rest = line;
        while let Some(at) = rest.find(from) {
            let before = rest[..at].chars().next_back();
            let after = rest[at + from.len()..].chars().next();
            let ok =
                before.is_none_or(|c| !is_ident_char(c)) && after.is_none_or(|c| !is_ident_char(c));
            out.push_str(&rest[..at]);
            out.push_str(if ok { to } else { from });
            rest = &rest[at + from.len()..];
        }
        out.push_str(rest);
    }
    out
}

fn has_word(text: &str, word: &str) -> bool {
    replace_word(text, word, "\u{1}", true).contains('\u{1}')
}

fn package_line(text: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let name = l
            .trim()
            .strip_prefix("package ")?
            .trim_end_matches(';')
            .trim();
        (!name.is_empty()).then(|| name.to_string())
    })
}

fn set_package(text: &str, package: &str) -> String {
    let new_line = if package.is_empty() {
        String::new()
    } else {
        format!("package {package};")
    };
    let mut done = false;
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        if !done && line.trim().starts_with("package ") && line.trim().ends_with(';') {
            done = true;
            if !new_line.is_empty() {
                out.push(new_line.clone());
            }
            continue;
        }
        out.push(line.to_string());
    }
    if !done && !new_line.is_empty() {
        out.insert(0, String::new());
        out.insert(0, new_line);
    }
    let mut s = out.join("\n");
    if text.ends_with('\n') {
        s.push('\n');
    }
    s
}

/// Adds `import fqn;` after the last import (or the package line) unless present.
fn add_import(text: &str, fqn: &str) -> String {
    let line = format!("import {fqn};");
    if text.lines().any(|l| l.trim() == line) {
        return text.to_string();
    }
    let lines: Vec<&str> = text.lines().collect();
    let last_import = lines.iter().rposition(|l| l.trim().starts_with("import "));
    let package_at = lines.iter().position(|l| l.trim().starts_with("package "));
    let mut out: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    match (last_import, package_at) {
        (Some(ix), _) => out.insert(ix + 1, line),
        (None, Some(ix)) => {
            out.insert(ix + 1, line);
            out.insert(ix + 1, String::new());
        }
        (None, None) => {
            out.insert(0, String::new());
            out.insert(0, line);
        }
    }
    let mut s = out.join("\n");
    if text.ends_with('\n') {
        s.push('\n');
    }
    s
}

fn fqn(package: &str, name: &str) -> String {
    if package.is_empty() {
        name.to_string()
    } else {
        format!("{package}.{name}")
    }
}

/// Replaces `old` with `new` where `old` is a complete dotted name (not a
/// prefix of a longer identifier).
fn replace_qualified(text: &str, old: &str, new: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(old) {
        let before = rest[..at].chars().next_back();
        let after = rest[at + old.len()..].chars().next();
        let ok = before.is_none_or(|c| !is_ident_char(c) && c != '.')
            && after.is_none_or(|c| !is_ident_char(c));
        out.push_str(&rest[..at]);
        out.push_str(if ok { new } else { old });
        rest = &rest[at + old.len()..];
    }
    out.push_str(rest);
    out
}

/// Fixes the Java sources after `.java` files moved / were renamed on disk:
/// the moved files' `package` line, a renamed type's own name, imports and
/// uses elsewhere in `roots`. Returns the files rewritten.
pub fn refactor_moved(roots: &[PathBuf], moved: &[MovedFile]) -> Vec<PathBuf> {
    // Several moves in a row (multi-select) run on separate threads; their
    // read-modify-write passes over the same files must not interleave.
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    struct Plan {
        old_pkg: String,
        new_pkg: String,
        old_name: String,
        new_name: String,
        old_dir: PathBuf,
    }
    let mut plans: Vec<(&MovedFile, Plan)> = Vec::new();
    for m in moved {
        let Some(old_dir) = m.old.parent() else {
            continue;
        };
        let Some(new_dir) = m.new.parent() else {
            continue;
        };
        let old_name = m.old.file_stem().map(|s| s.to_string_lossy().into_owned());
        let new_name = m.new.file_stem().map(|s| s.to_string_lossy().into_owned());
        let (Some(old_name), Some(new_name)) = (old_name, new_name) else {
            continue;
        };
        // The package comes from the new location; the old one from the file's
        // own declaration (the old path may be gone, so it is not derivable).
        let text = std::fs::read_to_string(&m.new).unwrap_or_default();
        let declared = package_line(&text);
        let Some(new_pkg) = package_of(new_dir) else {
            continue;
        };
        let old_pkg = declared.or_else(|| package_of(old_dir)).unwrap_or_default();
        if old_pkg == new_pkg && old_name == new_name {
            continue;
        }
        plans.push((
            m,
            Plan {
                old_pkg,
                new_pkg,
                old_name,
                new_name,
                old_dir: old_dir.to_path_buf(),
            },
        ));
    }
    if plans.is_empty() {
        return vec![];
    }
    let mut changed: Vec<PathBuf> = Vec::new();
    let moved_new: Vec<&Path> = moved.iter().map(|m| m.new.as_path()).collect();

    // 1. The moved files themselves.
    for (m, plan) in &plans {
        let Ok(text) = std::fs::read_to_string(&m.new) else {
            continue;
        };
        let mut out = set_package(&text, &plan.new_pkg);
        if plan.old_name != plan.new_name {
            out = replace_word(&out, &plan.old_name, &plan.new_name, true);
        }
        if plan.old_pkg != plan.new_pkg {
            // Types of the old package were reachable without an import.
            let moved_old_stems: Vec<String> = plans
                .iter()
                .filter(|(_, p)| p.old_pkg == plan.old_pkg)
                .map(|(_, p)| p.old_name.clone())
                .collect();
            let mut sibs: Vec<String> = Vec::new();
            if let Ok(rd) = std::fs::read_dir(&plan.old_dir) {
                for e in rd.flatten() {
                    let p = e.path();
                    if p.extension().is_some_and(|x| x == "java")
                        && let Some(stem) = p.file_stem().and_then(|s| s.to_str())
                    {
                        sibs.push(stem.to_string());
                    }
                }
            }
            for sib in sibs {
                if moved_old_stems.contains(&sib) || sib == plan.new_name {
                    continue;
                }
                if has_word(&out, &sib) {
                    out = add_import(&out, &fqn(&plan.old_pkg, &sib));
                }
            }
        }
        if out != text && std::fs::write(&m.new, &out).is_ok() {
            changed.push(m.new.clone());
        }
    }

    // 2. Everything else in the workspace.
    let mut files: Vec<PathBuf> = Vec::new();
    for root in roots {
        let walk = WalkBuilder::new(root)
            .hidden(true)
            .require_git(false)
            .filter_entry(|e| !SKIP_DIRS.iter().any(|d| e.file_name() == *d))
            .build();
        for e in walk.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "java")
                && !moved_new.contains(&p)
                && e.metadata().is_ok_and(|m| m.len() < 2_000_000)
            {
                files.push(p.to_path_buf());
            }
            if files.len() > 20_000 {
                break;
            }
        }
    }
    for file in files {
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        let my_pkg = package_line(&text).unwrap_or_default();
        let mut out = text.clone();
        for (_, plan) in &plans {
            let old_fqn = fqn(&plan.old_pkg, &plan.old_name);
            let new_fqn = fqn(&plan.new_pkg, &plan.new_name);
            let imported = out
                .lines()
                .any(|l| l.trim() == format!("import {old_fqn};"));
            let same_pkg_user = my_pkg == plan.old_pkg && !plan.old_pkg.is_empty()
                || (plan.old_pkg.is_empty() && my_pkg.is_empty());
            let uses_simple = plan.old_name != plan.new_name || plan.old_pkg != plan.new_pkg;
            if out.contains(&old_fqn) {
                out = replace_qualified(&out, &old_fqn, &new_fqn);
            }
            if (imported || same_pkg_user) && uses_simple {
                if plan.old_name != plan.new_name {
                    out = replace_word(&out, &plan.old_name, &plan.new_name, true);
                }
                if same_pkg_user
                    && !imported
                    && plan.old_pkg != plan.new_pkg
                    && has_word(&out, &plan.new_name)
                {
                    out = add_import(&out, &new_fqn);
                }
            }
        }
        if out != text && std::fs::write(&file, out).is_ok() {
            changed.push(file);
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn roots_packages_and_roles() {
        let main = Path::new("/w/app/src/main/java");
        assert_eq!(root_kind(main), Some(DirRole::Source));
        assert_eq!(
            root_kind(Path::new("/w/app/src/test/java")),
            Some(DirRole::TestSource)
        );
        assert_eq!(
            root_kind(Path::new("/w/app/src/main/resources")),
            Some(DirRole::Resources)
        );
        assert_eq!(root_kind(Path::new("/w/app/lib/java")), None);
        assert_eq!(
            package_of(&main.join("com/foo")).as_deref(),
            Some("com.foo")
        );
        assert_eq!(package_of(main).as_deref(), Some(""));
        assert_eq!(package_of(Path::new("/w/app/src/main")), None);
        assert_eq!(dir_role(&main.join("com")), Some(DirRole::Package));
        assert_eq!(
            qualified_name(&main.join("com/foo/Bar.java")).as_deref(),
            Some("com.foo.Bar")
        );
        assert_eq!(
            source_relative_path(&main.join("com/foo/Bar.java")).as_deref(),
            Some("com/foo/Bar.java")
        );
    }

    #[test]
    fn module_role_needs_a_build_file() {
        let tmp = tempfile::tempdir().unwrap();
        let m = tmp.path().join("api");
        std::fs::create_dir_all(&m).unwrap();
        assert_eq!(dir_role(&m), None);
        std::fs::write(m.join("pom.xml"), "<project/>").unwrap();
        assert_eq!(dir_role(&m), Some(DirRole::Module));
    }

    #[test]
    fn names_are_validated() {
        assert_eq!(
            parse_type_name("sub.Foo").unwrap(),
            (vec!["sub".to_string()], "Foo".to_string())
        );
        assert!(parse_type_name("class").is_err());
        assert!(parse_type_name("9Lives").is_err());
        assert!(parse_type_name("").is_err());
        assert!(parse_type_name("a b").is_err());
        assert_eq!(parse_package("com.foo").unwrap(), ["com", "foo"]);
        assert!(parse_package("com..foo").is_err());
    }

    #[test]
    fn create_type_derives_the_package() {
        let tmp = tempfile::tempdir().unwrap();
        let pkg = tmp.path().join("m/src/main/java/com/foo");
        std::fs::create_dir_all(&pkg).unwrap();
        let file = create_type(&pkg, JavaKind::Record, "Point").unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.starts_with("package com.foo;\n"));
        assert!(text.contains("public record Point()"));
        let nested = create_type(&pkg, JavaKind::Interface, "sub.Api").unwrap();
        assert!(nested.ends_with("com/foo/sub/Api.java"));
        assert!(
            std::fs::read_to_string(nested)
                .unwrap()
                .starts_with("package com.foo.sub;")
        );
        assert!(create_type(&pkg, JavaKind::Class, "Point").is_err());
    }

    #[test]
    fn create_type_outside_a_source_root_has_no_package() {
        let tmp = tempfile::tempdir().unwrap();
        let file = create_type(tmp.path(), JavaKind::Class, "Main").unwrap();
        assert_eq!(
            std::fs::read_to_string(file).unwrap(),
            "public class Main {\n\n}\n"
        );
    }

    #[test]
    fn spring_and_test_templates_import_what_they_use() {
        let t = render_type(JavaKind::Controller, "a.b", "Hello");
        assert!(t.contains("import org.springframework.web.bind.annotation.RestController;"));
        assert!(t.contains("@RestController\npublic class Hello"));
        assert!(render_type(JavaKind::JunitTest, "", "FooTest").contains("@Test"));
        assert!(render_type(JavaKind::Enum, "", "E").starts_with("public enum E"));
    }

    #[test]
    fn package_creation_nests() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("m/src/main/java");
        std::fs::create_dir_all(&root).unwrap();
        let dir = create_package(&root, "com.acme.core").unwrap();
        assert!(dir.ends_with("com/acme/core") && dir.is_dir());
        assert!(create_package(&root, "com.acme.core").is_err());
    }

    const PARENT_POM: &str = "<project>\n    <modelVersion>4.0.0</modelVersion>\n    <parent>\n        <groupId>org.springframework.boot</groupId>\n        <artifactId>spring-boot-starter-parent</artifactId>\n        <version>3.3.0</version>\n    </parent>\n    <groupId>com.acme</groupId>\n    <artifactId>shop</artifactId>\n    <version>1.0.0</version>\n</project>\n";

    #[test]
    fn pom_coordinates_prefer_own_values() {
        assert_eq!(
            pom_coordinates(PARENT_POM),
            Some(("com.acme".into(), "shop".into(), "1.0.0".into()))
        );
    }

    #[test]
    fn module_entry_makes_the_parent_a_pom() {
        let updated = pom_with_module(PARENT_POM, "api").unwrap();
        assert!(updated.contains("<module>api</module>"));
        assert!(updated.contains("<packaging>pom</packaging>"));
        // The packaging goes after the project's own artifactId, not the parent's.
        let own = updated.find("<artifactId>shop</artifactId>").unwrap();
        assert!(updated.find("<packaging>").unwrap() > own);
        assert!(pom_with_module(&updated, "api").is_none());
        let second = pom_with_module(&updated, "web").unwrap();
        assert_eq!(second.matches("<packaging>").count(), 1);
        assert!(second.contains("<module>api</module>") && second.contains("<module>web</module>"));
    }

    #[test]
    fn maven_module_is_created_and_registered() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("pom.xml"), PARENT_POM).unwrap();
        let dir = create_module(tmp.path(), "orders", true).unwrap();
        let child = std::fs::read_to_string(dir.join("pom.xml")).unwrap();
        assert!(child.contains("<artifactId>shop</artifactId>"));
        assert!(child.contains("<artifactId>orders</artifactId>"));
        assert!(child.contains("spring-boot-starter"));
        assert!(
            dir.join("src/main/java/com/acme/orders/OrdersApplication.java")
                .is_file()
        );
        assert!(dir.join("src/test/java").is_dir());
        let parent = std::fs::read_to_string(tmp.path().join("pom.xml")).unwrap();
        assert!(parent.contains("<module>orders</module>"));
        assert!(create_module(tmp.path(), "orders", false).is_err());
        assert!(create_module(tmp.path(), "bad name", false).is_err());
        assert!(can_add_spring_module(tmp.path()));
    }

    #[test]
    fn gradle_module_is_included() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("settings.gradle"), "rootProject.name = 'x'").unwrap();
        let dir = create_module(tmp.path(), "core", false).unwrap();
        assert!(dir.join("build.gradle").is_file());
        let settings = std::fs::read_to_string(tmp.path().join("settings.gradle")).unwrap();
        assert!(settings.contains("\ninclude 'core'\n"));
    }

    #[test]
    fn new_projects_get_build_file_and_main_class() {
        let tmp = tempfile::tempdir().unwrap();
        let maven =
            create_project(tmp.path(), "demo-app", "com.acme", ModuleTool::Maven, 21).unwrap();
        let pom = std::fs::read_to_string(maven.join("pom.xml")).unwrap();
        assert!(pom.contains("<artifactId>demo-app</artifactId>"));
        assert!(pom.contains("<maven.compiler.release>21<"));
        let main = maven.join("src/main/java/com/acme/demoapp/Main.java");
        assert!(
            std::fs::read_to_string(main)
                .unwrap()
                .contains("package com.acme.demoapp;")
        );
        assert!(maven.join("src/test/java/com/acme/demoapp").is_dir());
        assert_eq!(module_tool(&maven), Some(ModuleTool::Maven));

        let gradle = create_project(tmp.path(), "svc", "org.x", ModuleTool::Gradle, 17).unwrap();
        let build = std::fs::read_to_string(gradle.join("build.gradle")).unwrap();
        assert!(build.contains("mainClass = 'org.x.svc.Main'"));
        assert!(build.contains("options.release = 17"));
        assert!(gradle.join("src/main/java/org/x/svc/Main.java").is_file());
        assert_eq!(module_tool(&gradle), Some(ModuleTool::Gradle));
    }

    #[test]
    fn new_project_refuses_bad_input() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path();
        assert!(create_project(p, "", "com.a", ModuleTool::Maven, 21).is_err());
        assert!(create_project(p, "a b", "com.a", ModuleTool::Maven, 21).is_err());
        assert!(create_project(p, "ok", "com..a", ModuleTool::Maven, 21).is_err());
        assert!(create_project(p, "ok", "com.class", ModuleTool::Maven, 21).is_err());
        assert!(create_project(&p.join("missing"), "ok", "com.a", ModuleTool::Maven, 21).is_err());
        create_project(p, "ok", "com.a", ModuleTool::Maven, 21).unwrap();
        assert!(create_project(p, "ok", "com.a", ModuleTool::Maven, 21).is_err());
    }

    #[test]
    fn module_needs_a_build_file() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(create_module(tmp.path(), "x", false).is_err());
    }

    #[test]
    fn existing_folder_can_be_added_to_the_parent_pom() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("pom.xml"), PARENT_POM).unwrap();
        let sub = tmp.path().join("legacy");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("pom.xml"), "<project/>").unwrap();
        assert_eq!(unlisted_maven_parent(&sub), Some(tmp.path().to_path_buf()));
        add_existing_module(&sub).unwrap();
        assert_eq!(unlisted_maven_parent(&sub), None);
    }

    #[test]
    fn replace_word_respects_identifier_boundaries() {
        assert_eq!(
            replace_word("Foo FooBar xFoo Foo.x\n", "Foo", "Baz", true),
            "Baz FooBar xFoo Baz.x\n"
        );
        assert_eq!(
            replace_word("import a.Foo;\nFoo f;\n", "Foo", "Baz", true),
            "import a.Foo;\nBaz f;\n"
        );
    }

    #[test]
    fn moving_a_file_updates_package_and_imports() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("m/src/main/java");
        write(
            &src.join("app/Util.java"),
            "package app;\n\npublic class Util {\n    Helper h;\n}\n",
        );
        write(
            &src.join("app/Helper.java"),
            "package app;\n\nclass Helper {}\n",
        );
        write(
            &src.join("app/User.java"),
            "package app;\n\npublic class User {\n    Util u;\n}\n",
        );
        write(
            &src.join("other/Client.java"),
            "package other;\n\nimport app.Util;\n\nclass Client {\n    Util u; // app.Util\n}\n",
        );
        // The move itself (the app does this part).
        let old = src.join("app/Util.java");
        let new = src.join("lib/Util.java");
        std::fs::create_dir_all(new.parent().unwrap()).unwrap();
        std::fs::rename(&old, &new).unwrap();
        let moved = moved_java_files(&old, &new);
        let changed = refactor_moved(&[tmp.path().to_path_buf()], &moved);
        assert_eq!(changed.len(), 3);
        let util = std::fs::read_to_string(&new).unwrap();
        assert!(util.starts_with("package lib;"), "{util}");
        assert!(util.contains("import app.Helper;"), "{util}");
        let client = std::fs::read_to_string(src.join("other/Client.java")).unwrap();
        assert!(client.contains("import lib.Util;"), "{client}");
        assert!(client.contains("// lib.Util"), "{client}");
        let user = std::fs::read_to_string(src.join("app/User.java")).unwrap();
        assert!(user.contains("import lib.Util;"), "{user}");
    }

    #[test]
    fn renaming_a_type_file_renames_uses() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("m/src/main/java");
        write(
            &src.join("app/Old.java"),
            "package app;\n\npublic class Old {\n    public Old() {}\n}\n",
        );
        write(
            &src.join("app/Peer.java"),
            "package app;\n\nclass Peer {\n    Old o = new Old();\n}\n",
        );
        write(
            &src.join("x/Far.java"),
            "package x;\n\nimport app.Old;\n\nclass Far {\n    Old o;\n    Older keep;\n}\n",
        );
        let old = src.join("app/Old.java");
        let new = src.join("app/Fresh.java");
        std::fs::rename(&old, &new).unwrap();
        refactor_moved(&[tmp.path().to_path_buf()], &moved_java_files(&old, &new));
        let fresh = std::fs::read_to_string(&new).unwrap();
        assert!(fresh.contains("public class Fresh") && fresh.contains("public Fresh()"));
        let peer = std::fs::read_to_string(src.join("app/Peer.java")).unwrap();
        assert!(peer.contains("Fresh o = new Fresh();"), "{peer}");
        let far = std::fs::read_to_string(src.join("x/Far.java")).unwrap();
        assert!(
            far.contains("import app.Fresh;") && far.contains("Fresh o;"),
            "{far}"
        );
        assert!(far.contains("Older keep;"), "{far}");
    }

    #[test]
    fn renaming_a_package_folder_rewrites_every_file_in_it() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("m/src/main/java");
        write(
            &src.join("old/A.java"),
            "package old;\n\npublic class A {\n    B b;\n}\n",
        );
        write(
            &src.join("old/B.java"),
            "package old;\n\npublic class B {}\n",
        );
        write(
            &src.join("use/U.java"),
            "package use;\n\nimport old.A;\nimport old.B;\n\nclass U {}\n",
        );
        let from = src.join("old");
        let to = src.join("fresh");
        std::fs::rename(&from, &to).unwrap();
        refactor_moved(&[tmp.path().to_path_buf()], &moved_java_files(&from, &to));
        let a = std::fs::read_to_string(to.join("A.java")).unwrap();
        assert!(a.starts_with("package fresh;"));
        // B moved together with A: no import of the old package appears.
        assert!(!a.contains("import old"), "{a}");
        let u = std::fs::read_to_string(src.join("use/U.java")).unwrap();
        assert!(
            u.contains("import fresh.A;") && u.contains("import fresh.B;"),
            "{u}"
        );
    }

    #[test]
    fn non_java_moves_are_ignored() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("a.txt");
        std::fs::write(&f, "x").unwrap();
        assert!(moved_java_files(Path::new("/old/a.txt"), &f).is_empty());
    }
}
