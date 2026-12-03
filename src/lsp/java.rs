//! How Isengard launches `jdtls` (Eclipse JDT Language Server).
//!
//! Two JDKs are involved: the **server JDK** runs jdtls itself (must be
//! [`JDTLS_MIN_JAVA`]+, picked automatically), the **project JDK** is the one
//! the user chose; it becomes jdtls' default runtime so diagnostics and
//! completions match what Maven/Gradle will compile with.
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::registry::ResolvedServerSpec;
use crate::jdk::{Jdk, java_exe};

/// jdtls itself needs this Java feature release (projects may target older).
pub const JDTLS_MIN_JAVA: u32 = 21;
/// Default `-Xmx` for jdtls; override with `config.json` `java.jdtls_xmx`.
pub const DEFAULT_XMX: &str = "1g";

/// Everything the host needs to start jdtls for the current workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JavaLaunch {
    /// JDK home that runs jdtls.
    pub server_home: PathBuf,
    /// Every installed JDK, offered to jdtls as a runtime.
    pub runtimes: Vec<(u32, PathBuf)>,
    /// The user's project JDK (jdtls' default runtime).
    pub project_home: Option<PathBuf>,
    pub xmx: String,
    /// Lombok jar to load as a `-javaagent` (the project uses Lombok).
    pub lombok: Option<PathBuf>,
    /// Maven user settings file (`java.configuration.maven.userSettings`).
    pub maven_settings: Option<PathBuf>,
    /// Maven local repository, passed to jdtls' JVM as `maven.repo.local`.
    pub maven_repo: Option<PathBuf>,
}

impl JavaLaunch {
    /// `None` when no installed JDK can run jdtls.
    pub fn from_jdks(jdks: &[Jdk], project: Option<&Jdk>, xmx: Option<&str>) -> Option<Self> {
        let server = jdks
            .iter()
            .filter(|j| j.major >= JDTLS_MIN_JAVA)
            .max_by_key(|j| j.major)?;
        Some(Self {
            server_home: server.home.clone(),
            runtimes: jdks.iter().map(|j| (j.major, j.home.clone())).collect(),
            project_home: project.map(|j| j.home.clone()),
            xmx: xmx
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(DEFAULT_XMX)
                .to_string(),
            lombok: None,
            maven_settings: None,
            maven_repo: None,
        })
    }

    pub fn with_lombok(mut self, lombok: Option<PathBuf>) -> Self {
        self.lombok = lombok;
        self
    }

    pub fn with_maven(mut self, settings: Option<PathBuf>, repo: Option<PathBuf>) -> Self {
        self.maven_settings = settings;
        self.maven_repo = repo;
        self
    }

    /// Env / args for the resolved `jdtls`. Isengard's own launcher reads
    /// `ISENGARD_*`; a `jdtls` found on `PATH` (Python launcher) gets
    /// `JAVA_HOME` + `-data` instead.
    pub fn apply(&self, spec: &mut ResolvedServerSpec, folder: &Path, app_local: bool) {
        let data = data_dir(folder);
        let _ = std::fs::create_dir_all(&data);
        let java = java_exe(&self.server_home);
        // Read by any JVM, so it works for our launcher and a `PATH` one.
        // Keep jdtls's `.project` / `.classpath` / `.factorypath` / `.settings/`
        // in its own workspace, not beside every `pom.xml` (they would show up
        // as untracked files in Source Control). A JVM property, not an LSP
        // setting: jdtls reads it with `System.getProperty`.
        let mut jvm = vec!["-Djava.import.generatesMetadataFilesAtProjectRoot=false".to_string()];
        if let Some(repo) = &self.maven_repo {
            jvm.push(format!("\"-Dmaven.repo.local={}\"", repo.display()));
        }
        spec.env.push(("JAVA_TOOL_OPTIONS".into(), jvm.join(" ")));
        if app_local {
            // An older launcher script lacks newer switches (e.g. Lombok).
            let _ = super::install::refresh_jdtls_launcher();
            spec.env.extend([
                ("ISENGARD_JAVA".into(), java.to_string_lossy().into_owned()),
                ("ISENGARD_JDTLS_XMX".into(), self.xmx.clone()),
                (
                    "ISENGARD_JDTLS_DATA".into(),
                    data.to_string_lossy().into_owned(),
                ),
            ]);
            if let Some(lombok) = &self.lombok {
                spec.env.push((
                    "ISENGARD_JDTLS_LOMBOK".into(),
                    lombok.to_string_lossy().into_owned(),
                ));
            }
        } else {
            if let Some(lombok) = &self.lombok {
                // The Python launcher forwards `--jvm-arg` to the JVM.
                spec.args
                    .push(format!("--jvm-arg=-javaagent:{}", lombok.display()));
            }
            spec.env.push((
                "JAVA_HOME".into(),
                self.server_home.to_string_lossy().into_owned(),
            ));
            spec.args
                .extend(["-data".into(), data.to_string_lossy().into_owned()]);
        }
    }

    /// LSP `initializationOptions`: the JDKs jdtls may compile against.
    pub fn init_options(&self) -> Value {
        let runtimes: Vec<Value> = self
            .runtimes
            .iter()
            .map(|(major, home)| {
                let mut entry = json!({ "name": runtime_name(*major), "path": home });
                if self.project_home.as_deref() == Some(home.as_path()) {
                    entry["default"] = json!(true);
                }
                entry
            })
            .collect();
        let mut configuration = json!({
            "runtimes": runtimes,
            // Default is "interactive": jdtls asks (an actionable
            // notification we do not show) before re-importing after a
            // pom change — so nothing would happen. We want it to reload.
            "updateBuildConfiguration": "automatic",
        });
        if let Some(file) = &self.maven_settings {
            configuration["maven"] = json!({ "userSettings": file });
        }
        json!({
            // Without `classFileContentsSupport` jdtls answers Go to Definition
            // on a JDK / library type with nothing: it has no way to hand us the
            // class (we fetch its source with `java/classFileContents`).
            "extendedClientCapabilities": { "classFileContentsSupport": true },
            "settings": { "java": { "configuration": configuration } }
        })
    }
}

/// The Lombok agent for jdtls: Isengard's own jar (newest pinned release, so it
/// understands the newest JDKs) first, else the newest `lombok-*.jar` in the
/// local Maven repository.
pub fn find_lombok() -> Option<PathBuf> {
    let m2 = dirs::home_dir().map(|h| h.join(".m2/repository/org/projectlombok/lombok"));
    find_lombok_in(
        &super::install::lombok_jar_path(&super::install::lsp_root()),
        m2.as_deref(),
    )
}

pub(super) fn find_lombok_in(app_local: &Path, m2_dir: Option<&Path>) -> Option<PathBuf> {
    if app_local.is_file() {
        return Some(app_local.to_path_buf());
    }
    let mut versions: Vec<(Vec<u32>, PathBuf)> = std::fs::read_dir(m2_dir?)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let nums: Vec<u32> = name
                .split('.')
                .map(str::parse)
                .collect::<Result<_, _>>()
                .ok()?;
            let jar = entry.path().join(format!("lombok-{name}.jar"));
            jar.is_file().then_some((nums, jar))
        })
        .collect();
    versions.sort();
    versions.pop().map(|(_, jar)| jar)
}

/// jdtls execution-environment name: `JavaSE-1.8`, `JavaSE-17`, …
pub fn runtime_name(major: u32) -> String {
    if major <= 8 {
        "JavaSE-1.8".to_string()
    } else {
        format!("JavaSE-{major}")
    }
}

/// Per-workspace jdtls index (`-data`), under the cache dir so it can be wiped.
pub fn data_dir(folder: &Path) -> PathBuf {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    folder.hash(&mut hasher);
    dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("isengard")
        .join("jdtls-data")
        .join(format!("{:016x}", hasher.finish()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jdk(major: u32, home: &str) -> Jdk {
        Jdk {
            home: home.into(),
            version: format!("{major}.0.1"),
            major,
            vendor: String::new(),
        }
    }

    fn spec() -> ResolvedServerSpec {
        ResolvedServerSpec {
            command: "jdtls".into(),
            args: vec![],
            language_id: "java".into(),
            env: vec![],
        }
    }

    #[test]
    fn server_jdk_is_newest_21_plus_even_for_a_java_8_project() {
        let jdks = [jdk(21, "/j21"), jdk(17, "/j17"), jdk(8, "/j8")];
        let launch = JavaLaunch::from_jdks(&jdks, Some(&jdks[2]), None).unwrap();
        assert_eq!(launch.server_home, Path::new("/j21"));
        assert_eq!(launch.project_home.as_deref(), Some(Path::new("/j8")));
        assert_eq!(launch.xmx, "1g");
    }

    #[test]
    fn no_jdk_21_means_no_launch() {
        let jdks = [jdk(17, "/j17"), jdk(8, "/j8")];
        assert!(JavaLaunch::from_jdks(&jdks, None, None).is_none());
    }

    #[test]
    fn runtimes_mark_the_project_jdk_default() {
        let jdks = [jdk(21, "/j21"), jdk(8, "/j8")];
        let launch = JavaLaunch::from_jdks(&jdks, Some(&jdks[1]), Some("512m")).unwrap();
        let opts = launch.init_options();
        let runtimes = opts["settings"]["java"]["configuration"]["runtimes"]
            .as_array()
            .unwrap();
        assert_eq!(runtimes[1]["name"], "JavaSE-1.8");
        assert_eq!(runtimes[1]["default"], true);
        assert!(runtimes[0].get("default").is_none());
        assert_eq!(launch.xmx, "512m");
    }

    #[test]
    fn maven_options_reach_jdtls_settings_and_jvm() {
        let launch = JavaLaunch::from_jdks(&[jdk(21, "/j21")], None, None)
            .unwrap()
            .with_maven(Some("/m/settings.xml".into()), Some("/m/repo".into()));
        let opts = launch.init_options();
        assert_eq!(
            opts["settings"]["java"]["configuration"]["maven"]["userSettings"],
            "/m/settings.xml"
        );
        let mut spec = spec();
        launch.apply(&mut spec, Path::new("/proj"), true);
        assert!(spec.env.iter().any(|(k, v)| {
            k == "JAVA_TOOL_OPTIONS" && v.contains("\"-Dmaven.repo.local=/m/repo\"")
        }));
        // Unset → nothing is passed.
        let plain = JavaLaunch::from_jdks(&[jdk(21, "/j21")], None, None).unwrap();
        assert!(plain.init_options()["settings"]["java"]["configuration"]["maven"].is_null());
    }

    #[test]
    fn apply_sets_launcher_env_or_path_args() {
        let launch = JavaLaunch::from_jdks(&[jdk(21, "/j21")], None, None).unwrap();
        let mut local = spec();
        launch.apply(&mut local, Path::new("/proj"), true);
        let keys: Vec<_> = local.env.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(
            keys,
            [
                "JAVA_TOOL_OPTIONS",
                "ISENGARD_JAVA",
                "ISENGARD_JDTLS_XMX",
                "ISENGARD_JDTLS_DATA"
            ]
        );
        assert!(
            local.env[0]
                .1
                .contains("-Djava.import.generatesMetadataFilesAtProjectRoot=false")
        );
        assert!(local.args.is_empty());

        let mut path = spec();
        launch.apply(&mut path, Path::new("/proj"), false);
        assert!(path.env.iter().any(|(k, _)| k == "JAVA_HOME"));
        assert_eq!(path.args[0], "-data");
    }

    #[test]
    fn data_dir_differs_per_folder() {
        assert_ne!(data_dir(Path::new("/a")), data_dir(Path::new("/b")));
    }

    #[test]
    fn lombok_prefers_our_jar_then_the_newest_in_m2() {
        let dir = tempfile::tempdir().unwrap();
        let m2 = dir.path().join("lombok");
        for v in ["1.18.9", "1.18.34", "1.18.46"] {
            let d = m2.join(v);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join(format!("lombok-{v}.jar")), "").unwrap();
        }
        std::fs::create_dir_all(m2.join("1.18.99")).unwrap(); // no jar: skipped
        let ours = dir.path().join("lombok.jar");
        let found = find_lombok_in(&ours, Some(&m2)).unwrap();
        assert!(
            found.ends_with("1.18.46/lombok-1.18.46.jar"),
            "numeric, not text, order"
        );

        std::fs::write(&ours, "").unwrap();
        assert_eq!(find_lombok_in(&ours, Some(&m2)), Some(ours));
        assert!(find_lombok_in(&dir.path().join("none.jar"), None).is_none());
    }
}
