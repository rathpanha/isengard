//! JDK selection for Java projects. Isengard never installs a JDK: it scans
//! for the ones the user has (`crate::jdk`), offers a per-workspace picker in
//! the status bar, and shows a dialog when none exists.
use super::*;
use crate::terminal::panel::{TaskExited, TaskSpec};

/// What a launch is an instance of (see [`TaskSpec`]).
struct Launch {
    title: Option<String>,
    group: String,
    extra: bool,
    instance: Option<u32>,
    /// Handed to the process as its environment (never put on the command line).
    env: Vec<(String, String)>,
    /// Maven reactor module to run from the reactor root (see
    /// [`crate::java_tasks::Build::reactor_command`]).
    reactor: Option<String>,
}

/// A service of a Maven reactor that waits for the shared build.
struct Queued {
    build: crate::java_tasks::Build,
    task: crate::java_tasks::Task,
    rel: String,
    launch: Launch,
}

/// The shared build in progress and the services that start when it succeeds.
struct Batch {
    id: u64,
    /// Group key of the build's task tab.
    group: String,
    services: Vec<Queued>,
    clean: bool,
    has_tab: bool,
}

/// Launches of one Maven reactor. Their builds write the same `target/`
/// folders, so only one build runs at a time.
#[derive(Default)]
pub(super) struct ReactorQueue {
    waiting: Vec<Queued>,
    batch: Option<Batch>,
    batches: u64,
}

/// A restart keeps the kind and number of the instance it replaces.
#[derive(Clone, Copy)]
struct Restart {
    extra: bool,
    instance: u32,
}

impl IsengardApp {
    pub(super) fn ensure_jdks(&mut self) {
        // Tests must not depend on the machine's JDKs.
        if self.jdks_scanned || cfg!(test) {
            return;
        }
        self.jdks_scanned = true;
        self.jdks = crate::jdk::scan(&self.config.java.homes);
    }

    /// The JDK in use for this workspace.
    pub(super) fn active_jdk(&self) -> Option<&crate::jdk::Jdk> {
        crate::jdk::choose(&self.jdks, self.java_home.as_deref())
    }

    /// Show the JDK item: a Java file is active, or the folders hold a build file.
    pub(super) fn java_context(&self) -> bool {
        self.java_project
            || self
                .tabs
                .active()
                .is_some_and(|t| t.language() == Some(Language::Java))
    }

    /// First Java context with no JDK installed → tell the user (once per run).
    pub(super) fn check_jdk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.java_context() {
            return;
        }
        self.ensure_jdks();
        if self.jdks.is_empty() && !self.jdk_missing_shown && !cfg!(test) {
            self.show_jdk_missing(window, cx);
        }
    }

    pub(super) fn show_jdk_missing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.jdk_missing_shown = true;
        let app = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, window, _| {
            let (app_scan, app_add) = (app.clone(), app.clone());
            center_dialog(
                dialog
                    .title("No JDK found")
                    .child(
                        "Java projects need a JDK (21 or newer recommended). Isengard does \
                         not install one for you — install a JDK, then Re-scan, or point \
                         Isengard at one you already have.",
                    )
                    .footer(
                        DialogFooter::new()
                            .gap_2()
                            .child(
                                Button::new("jdk-download")
                                    .cursor_pointer()
                                    .outline()
                                    .label("Download JDK")
                                    .on_click(|_, _, _| {
                                        let _ = open::that_detached(crate::jdk::DOWNLOAD_URL);
                                    }),
                            )
                            .child(
                                Button::new("jdk-add-existing")
                                    .cursor_pointer()
                                    .outline()
                                    .label("Add JDK…")
                                    .on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        _ = app_add.update(cx, |this, cx| this.add_jdk(window, cx));
                                    }),
                            )
                            .child(
                                Button::new("jdk-rescan-dialog")
                                    .cursor_pointer()
                                    .primary()
                                    .label("Re-scan")
                                    .on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        _ = app_scan
                                            .update(cx, |this, cx| this.rescan_jdks(window, cx));
                                    }),
                            ),
                    ),
                window,
            )
        });
    }

    /// Re-run discovery (after the user installed a JDK). Still none → ask again.
    pub(super) fn rescan_jdks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.jdks_scanned = false;
        self.ensure_jdks();
        if self.jdks.is_empty() {
            self.show_jdk_missing(window, cx);
        } else {
            notify_success(format!("Found {} JDK(s)", self.jdks.len()), window, cx);
            self.jdtls_old_jdk_warned = false;
            self.refresh_java_launch(window, cx);
        }
        cx.notify();
    }

    /// Feed the JDKs to the language host. jdtls needs a JDK 21+ to run; when
    /// only older ones exist, say so once instead of failing silently.
    pub(super) fn refresh_java_launch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_jdks();
        let lombok = if self.java_lombok {
            crate::lsp::find_lombok()
        } else {
            None
        };
        if self.java_lombok && lombok.is_none() && !self.java_lombok_offered && !cfg!(test) {
            self.java_lombok_offered = true;
            self.offer_lombok_download(window, cx);
        }
        let launch = crate::lsp::JavaLaunch::from_jdks(
            &self.jdks,
            self.active_jdk(),
            self.config.java.jdtls_xmx.as_deref(),
        )
        .map(|launch| {
            launch.with_lombok(lombok).with_maven(
                self.java_maven.settings.clone(),
                self.java_maven.repo.clone(),
            )
        });
        if launch.is_none() && !self.jdks.is_empty() && !self.jdtls_old_jdk_warned {
            self.jdtls_old_jdk_warned = true;
            notify_warning(
                format!(
                    "Java IntelliSense needs a JDK {}+ to run its language server (projects \
                     can still target older Java). Install one, then Re-scan.",
                    crate::lsp::JDTLS_MIN_JAVA
                ),
                window,
                cx,
            );
        }
        self.lsp.set_java(launch);
        self.sync_terminal_java_env(cx);
    }

    /// The project uses Lombok and no `lombok.jar` exists on this machine:
    /// offer to fetch the pinned release into Isengard's data folder.
    pub(super) fn offer_lombok_download(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_choice_dialog(
            "Download Lombok?",
            "This project uses Lombok. Without its agent, Java IntelliSense reports false \
             errors (for example “blank final field may not have been initialized”). \
             Download lombok.jar (2 MB) from Maven Central into Isengard's data folder?",
            "Not now",
            "Download",
            |_, _, _| {},
            |this, window, cx| this.download_lombok(window, cx),
            window,
            cx,
        );
    }

    pub(super) fn download_lombok(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, window| {
            let result = window
                .background_spawn(
                    async move { crate::lsp::install_lombok(&crate::lsp::lsp_root()) },
                )
                .await;
            this.update_in(window, |this, window, cx| match result {
                Ok(()) => {
                    notify_success(
                        "Lombok downloaded — restarting Java language server",
                        window,
                        cx,
                    );
                    this.refresh_java_launch(window, cx);
                    this.restart_lsp_servers(window, cx);
                }
                Err(err) => notify_error(format!("Lombok download failed: {err}"), window, cx),
            })
            .ok();
        })
        .detach();
    }

    /// Pick the project JDK; a running jdtls restarts to compile against it.
    pub(super) fn select_jdk(
        &mut self,
        home: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.java_home.as_ref() == Some(&home) {
            return;
        }
        self.java_home = Some(home);
        self.persist_session(cx);
        self.refresh_java_launch(window, cx);
        if self
            .tabs
            .iter()
            .any(|t| t.language() == Some(Language::Java))
        {
            self.restart_lsp_servers(window, cx);
        }
        cx.notify();
    }

    /// Folder picker for a JDK outside the places we scan.
    pub(super) fn add_jdk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Add JDK".into()),
        });
        cx.spawn_in(window, async move |this, window| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(chosen) = paths.into_iter().next() else {
                return;
            };
            this.update_in(window, |this, window, cx| {
                this.register_jdk(&chosen, window, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Validate `home`, remember it globally and make it this workspace's JDK.
    pub(super) fn register_jdk(
        &mut self,
        home: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(jdk) = crate::jdk::inspect(home) else {
            notify_error(
                format!(
                    "Not a JDK (needs bin/javac and a release file): {}",
                    home.display()
                ),
                window,
                cx,
            );
            return;
        };
        if !self.config.java.homes.contains(&jdk.home) {
            self.config.java.homes.push(jdk.home.clone());
            self.config.save();
        }
        let real = jdk.home.canonicalize().unwrap_or_else(|_| jdk.home.clone());
        self.jdks_scanned = false;
        self.ensure_jdks();
        if cfg!(test) && !self.jdks.iter().any(|j| j.home == real) {
            self.jdks.push(crate::jdk::Jdk {
                home: real.clone(),
                ..jdk
            });
        }
        self.select_jdk(real, window, cx);
    }

    /// Run build `build`'s task `task` (menu indices) in a terminal tab.
    pub(super) fn run_java_task(
        &mut self,
        build: usize,
        task: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((build, task)) = self
            .java_builds
            .get(build)
            .and_then(|b| Some((b.clone(), b.tasks.get(task)?.clone())))
        else {
            return;
        };
        let group = crate::java_tasks::task_group_key(&build.root, &task.label);
        let launch = Launch {
            title: None,
            group,
            extra: false,
            instance: None,
            env: Vec::new(),
            reactor: None,
        };
        self.launch_task(build, task, launch, window, cx);
    }

    /// Run a saved run configuration.
    pub(super) fn run_java_config(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(config) = self.java_runs.get(index).cloned() else {
            return;
        };
        let Some(build) = self
            .java_builds
            .iter()
            .find(|b| b.root == config.root)
            .cloned()
        else {
            return notify_error(
                format!(
                    "{} no longer has a Maven / Gradle build",
                    config.root.display()
                ),
                window,
                cx,
            );
        };
        let group = crate::java_tasks::task_group_key(&build.root, &config.name);
        let task = crate::java_tasks::Task {
            label: config.name,
            args: vec![config.args],
        };
        let launch = Launch {
            title: None,
            group,
            extra: false,
            instance: None,
            env: Vec::new(),
            reactor: None,
        };
        self.launch_task(build, task, launch, window, cx);
    }

    /// Instances of `group` that are still running.
    fn running_in_group(&self, group: &str, cx: &App) -> Vec<crate::terminal::panel::RunningTask> {
        self.terminal
            .read(cx)
            .running_tasks()
            .into_iter()
            .filter(|t| t.group == group)
            .collect()
    }

    /// A service runs one instance at a time unless it is ticked "Allow
    /// multiple instances": when `group` already runs, show its tab and say how
    /// to start another.
    fn may_start(
        &mut self,
        group: &str,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let running = self.running_in_group(group, cx);
        let allowed = self.java_multi_services.contains(group);
        // A start that has no tab yet counts: a double click must not start two.
        if running.is_empty() {
            return allowed || !self.java_launching.contains_key(group);
        }
        if allowed {
            return true;
        }
        let first = &running[0];
        self.focus_java_task(first.id, window, cx);
        notify_warning(
            format!(
                "{name} is already running — tick “Allow multiple instances” on it to start another"
            ),
            window,
            cx,
        );
        false
    }

    /// Sources and build files changed on disk (a watcher batch): tell jdtls —
    /// it only knows what the editor sends, so a pom edited by `git pull` or a
    /// generator would otherwise go unnoticed — and keep the Java view in step.
    pub(super) fn java_files_changed(
        &mut self,
        batch: &[crate::watch::FsChange],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::lsp::{FILE_CHANGED, FILE_CREATED, FILE_DELETED};
        let changes: Vec<(PathBuf, u8)> = batch
            .iter()
            .filter(|c| crate::java_tasks::is_jdtls_watched(&c.path))
            .map(|c| {
                let kind = match (c.structural, c.path.exists()) {
                    (true, true) => FILE_CREATED,
                    (true, false) => FILE_DELETED,
                    (false, _) => FILE_CHANGED,
                };
                (c.path.clone(), kind)
            })
            .collect();
        if changes.is_empty() {
            return;
        }
        self.lsp.notify_watched_files("jdtls", &changes);
        let build_changed = changes.iter().any(|(p, _)| {
            p.extension().is_none_or(|e| e != "java")
                && p.file_name().is_some_and(|n| n != "lombok.config")
        });
        self.refresh_java_build_info(build_changed, window, cx);
    }

    /// Re-read what the Java view and the jdtls launch derive from the build
    /// files: builds, services, and whether the project now uses Lombok.
    fn refresh_java_build_info(
        &mut self,
        build_files_changed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.java_builds = crate::java_tasks::detect_all(self.workspace.folders());
        if build_files_changed {
            let lombok = crate::java_tasks::uses_lombok(self.workspace.folders());
            if lombok && !self.java_lombok {
                // Lombok was just added to a build file: the running jdtls has
                // no agent yet, so start it again with one.
                self.java_lombok = true;
                self.refresh_java_launch(window, cx);
                self.restart_lsp_servers(window, cx);
            }
            self.java_lombok = lombok;
        }
        self.refresh_java_services(cx);
    }

    /// Maven / Gradle menu → Clean Java index…: ask first (the next import is
    /// a full one, a minute on a big project), then wipe and restart jdtls.
    pub(super) fn offer_clean_java_workspace(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_choice_dialog(
            "Clean the Java index?",
            "This deletes the Java language server's index for this workspace and restarts \
             it. Nothing in your project changes, but the next import starts from scratch \
             and takes longer. Use it when IntelliSense is stuck or shows stale errors.",
            "Clean & Restart",
            "Keep",
            |this, window, cx| this.clean_java_workspace(window, cx),
            |_, _, _| {},
            window,
            cx,
        );
    }

    /// Stop jdtls, delete its per-workspace index, start it again.
    pub(super) fn clean_java_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = self.workspace.folders().first().cloned() else {
            return;
        };
        let dir = crate::lsp::java_data_dir(&folder);
        let paths = self.lsp.stop_server("jdtls");
        self.clear_lsp_providers_for_paths(&paths, cx);
        notify_success("Cleaning the Java index…", window, cx);
        cx.spawn_in(window, async move |this, window| {
            let result = window
                .background_spawn(async move {
                    match std::fs::remove_dir_all(&dir) {
                        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                        _ => Ok(()),
                    }
                })
                .await;
            this.update_in(window, |this, window, cx| match result {
                Ok(()) => this.restart_lsp_servers(window, cx),
                Err(err) => {
                    notify_error(format!("Could not clean the Java index: {err}"), window, cx)
                }
            })
            .ok();
        })
        .detach();
    }

    /// Start jdtls for the open Java project without needing a `.java` tab.
    /// `announce`: toast what happens (a user asked) instead of staying quiet
    /// (opening the project).
    pub(super) fn start_java_server(
        &mut self,
        announce: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.java_context() {
            return;
        }
        self.lsp.set_settings(self.effective_config().lsp.clone());
        self.lsp.set_folders(self.workspace.folders().to_vec());
        self.check_jdk(window, cx);
        self.refresh_java_launch(window, cx);
        match self.lsp.start_server(Language::Java) {
            crate::lsp::AttachOutcome::NeedsStart {
                spec,
                init,
                path,
                language,
            } => {
                if announce {
                    notify_success("Starting the Java language server…", window, cx);
                }
                cx.notify();
                self.spawn_lsp_start(spec, init, path, language, window, cx);
            }
            // Already starting, or no JDK 21+ (already explained).
            crate::lsp::AttachOutcome::Done if !announce => {}
            crate::lsp::AttachOutcome::Done => {
                if matches!(
                    self.lsp.status_for("jdtls"),
                    crate::lsp::ServerDisplayStatus::Starting
                ) {
                    notify_success("The Java language server is starting…", window, cx);
                } else {
                    notify_warning(
                        "The Java language server cannot start — check the JDK in the status bar",
                        window,
                        cx,
                    );
                }
            }
        }
    }

    /// Maven / Gradle menu → Reload project: re-read the build files and make
    /// jdtls import the projects again (`java.project.import`). Progress shows
    /// in the status bar like the first import.
    pub(super) fn reload_java_projects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_java_build_info(true, window, cx);
        let Some(client) = self.lsp.client_for_key("jdtls") else {
            // No `.java` file open yet: start the server ourselves. A fresh
            // start imports the whole workspace, which is the reload.
            self.start_java_server(true, window, cx);
            return;
        };
        notify_success("Reloading Java projects…", window, cx);
        // Show it at once; jdtls does not always report a reload itself.
        self.lsp.apply_status(
            "jdtls",
            "Starting",
            "Reloading project",
            std::time::Instant::now(),
        );
        cx.notify();
        cx.spawn_in(window, async move |this, window| {
            let result = window
                .background_spawn(async move {
                    client.request_raw(
                        "workspace/executeCommand",
                        serde_json::json!({ "command": "java.project.import", "arguments": [] }),
                    )
                })
                .await;
            this.update_in(window, |this, window, cx| {
                let now = std::time::Instant::now();
                match result {
                    Ok(_) => {
                        this.lsp.apply_status("jdtls", "ServiceReady", "", now);
                    }
                    // A big workspace can outlast the request timeout while the
                    // import carries on (jdtls keeps reporting): only real
                    // failures are worth a toast.
                    Err(err) if err.to_string().contains("timed out") => {}
                    Err(err) => {
                        this.lsp
                            .apply_status("jdtls", "ProjectStatus", "Reload failed", now);
                        this.lsp.apply_status("jdtls", "ServiceReady", "", now);
                        notify_error(format!("Reload failed: {err:#}"), window, cx);
                    }
                }
                this.repaint_lsp_status_later(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Re-scan the workspace for runnable `main` classes (off the UI thread).
    pub(super) fn refresh_java_services(&mut self, cx: &mut Context<Self>) {
        self.java_services_gen += 1;
        let generation = self.java_services_gen;
        let folders = self.workspace.folders().to_vec();
        if folders.is_empty() {
            self.java_services.clear();
            self.sync_terminal_java_group(cx);
            return;
        }
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(async move { crate::java_tasks::scan_services(&folders) })
                .await;
            this.update(cx, |this, cx| {
                if this.java_services_gen == generation {
                    if this.java_services != found {
                        this.java_services = found;
                        cx.notify();
                    }
                    this.sync_terminal_java_group(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// The terminal panel offers its Services list for Java projects, also
    /// when the services sit below the workspace folders.
    pub(super) fn sync_terminal_java_group(&mut self, cx: &mut Context<Self>) {
        let java = self.java_project || !self.java_services.is_empty();
        self.terminal.update(cx, |term, cx| term.set_java(java, cx));
    }

    /// Start one service from the Java view.
    pub(super) fn run_java_service(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_service(index, None, window, cx);
    }

    /// `restart`: replaces an instance — same kind (primary / extra, so the
    /// port logic holds) and number, and no one-instance check.
    fn start_service(
        &mut self,
        index: usize,
        restart: Option<Restart>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(service) = self.java_services.get(index).cloned() else {
            return;
        };
        let title = service.name().to_string();
        let group = service.group_key();
        if restart.is_none() && !self.may_start(&group, &title, window, cx) {
            return;
        }
        let extra = restart.map(|r| r.extra).unwrap_or_else(|| {
            !self.running_in_group(&group, cx).is_empty()
                || self.java_launching.contains_key(&group)
        });
        let opts = self
            .java_service_options
            .get(&group)
            .cloned()
            .unwrap_or_default();
        if let Some((build, task, reactor)) = service.launch(extra, &opts) {
            let env =
                self.prepare_service_env(&group, &title, service.module.as_deref(), window, cx);
            let launch = Launch {
                title: Some(title),
                group,
                extra,
                instance: restart.map(|r| r.instance),
                env,
                reactor,
            };
            return self.launch_task(build, task, launch, window, cx);
        }
        self.ensure_jdks();
        let Some(jdk) = self.active_jdk().map(|j| j.home.clone()) else {
            return self.show_jdk_missing(window, cx);
        };
        let mut command = crate::java_tasks::single_file_command(&service.main, Some(&jdk));
        let env = self.prepare_service_env(&group, &title, None, window, cx);
        crate::java_tasks::apply_env(&mut command, env);
        let cwd = service
            .main
            .file
            .parent()
            .map_or_else(PathBuf::new, Path::to_path_buf);
        *self.java_launching.entry(group.clone()).or_default() += 1;
        let spec = TaskSpec {
            title,
            group,
            extra,
            instance: restart.map(|r| r.instance),
        };
        self.spawn_task_tab(cwd, spec, command, window, cx);
    }

    /// Start every service that is not running yet (the menu stays open).
    pub(super) fn start_all_java_services(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let running: Vec<String> = self
            .terminal
            .read(cx)
            .running_tasks()
            .into_iter()
            .map(|t| t.group)
            .collect();
        let todo: Vec<usize> = self
            .java_services
            .iter()
            .enumerate()
            .filter(|(_, s)| {
                let key = s.group_key();
                !s.test && !running.contains(&key) && !self.java_skip_start_all.contains(&key)
            })
            .map(|(i, _)| i)
            .collect();
        if todo.is_empty() {
            return notify_warning("Every service in Start all is already running", window, cx);
        }
        self.ensure_jdks();
        if self.active_jdk().is_none() {
            return self.show_jdk_missing(window, cx);
        }
        for i in todo {
            self.run_java_service(i, window, cx);
        }
    }

    /// Stop every running instance of one service / task. Their terminals
    /// close once the programs have exited.
    pub(super) fn stop_java_group(&mut self, group: &str, cx: &mut Context<Self>) {
        self.terminal
            .update(cx, |term, cx| term.stop_group(group, false, cx));
    }

    /// Stop every running instance of a service and start each again.
    pub(super) fn restart_java_group(&mut self, group: &str, cx: &mut Context<Self>) {
        self.terminal
            .update(cx, |term, cx| term.stop_group(group, true, cx));
    }

    /// Expand / collapse a service's instance list in the Java view.
    pub(super) fn toggle_java_group(&mut self, group: &str, cx: &mut Context<Self>) {
        if !self.java_expanded.remove(group) {
            self.java_expanded.insert(group.to_string());
        }
        cx.notify();
    }

    /// Services section → gear: VM options, program arguments and profiles.
    pub(super) fn edit_service_options(
        &mut self,
        group: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(service) = self.java_services.iter().find(|s| s.group_key() == group) else {
            return;
        };
        let (name, spring) = (service.name().to_string(), service.spring);
        let module = service.module.clone();
        let current = self
            .java_service_options
            .get(group)
            .cloned()
            .unwrap_or_default();
        let field = |placeholder: &'static str,
                     text: String,
                     window: &mut Window,
                     cx: &mut Context<Self>| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(text)
            })
        };
        let vm = cx.new(|cx| {
            gpui_kit::component::input::TextareaState::new(window, cx)
                .placeholder("e.g. -Xmx512m --add-opens=java.base/java.lang=ALL-UNNAMED")
                .default_value(current.vm_options)
                .auto_grow(3, 8)
        });
        let args = field("e.g. --debug", current.program_args, window, cx);
        let profiles = field("e.g. dev,local", current.profiles, window, cx);
        let multi = cx.new(|_| self.java_multi_services.contains(group));
        let (app_weak, module) = (cx.entity().downgrade(), module);
        let env = cx.new(|cx| {
            super::env_editor::EnvEditor::new("service-env", &current.env, window, cx)
                .with_preview(app_weak, module)
        });
        let (app, group) = (cx.entity().downgrade(), group.to_string());
        window.open_dialog(cx, move |dialog, window, cx| {
            let app_ok = app.clone();
            let group = group.clone();
            let (vm_ok, args_ok, profiles_ok) = (vm.clone(), args.clone(), profiles.clone());
            let (env_ok, env_global) = (env.clone(), app.clone());
            let (multi_ok, multi_on) = (multi.clone(), *multi.read(cx));
            let multi_box = multi.clone();
            center_dialog(
                dialog
                    .title(format!("Run options: {name}"))
                    .width(px(760.))
                    .child(
                        v_flex()
                            .gap_2()
                            .w_full()
                            .child("VM options")
                            .child(gpui_kit::component::input::Textarea::new(&vm).w_full())
                            .child("Program arguments")
                            .child(Input::new(&args).w_full())
                            .child("Active profiles (comma separated)")
                            .child(Input::new(&profiles).w_full())
                            .when(!spring, |col| {
                                col.child("VM options and profiles apply to Spring Boot services.")
                            })
                            .child(
                                gpui_kit::component::checkbox::Checkbox::new("service-multi")
                                    .checked(multi_on)
                                    .label("Allow multiple instances")
                                    .cursor_pointer()
                                    .on_click(move |checked: &bool, window, cx| {
                                        let on = *checked;
                                        multi_box.update(cx, |v, _| *v = on);
                                        window.refresh();
                                    }),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .pt_2()
                                    .child(div().flex_1().child("Environment variables"))
                                    .child(
                                        Button::new("service-env-global")
                                            .cursor_pointer()
                                            .outline()
                                            .small()
                                            .label("Global variables…")
                                            .on_click(move |_, window, cx| {
                                                _ = env_global.update(cx, |this, cx| {
                                                    this.edit_global_env(window, cx)
                                                });
                                            }),
                                    ),
                            )
                            .child(env.clone())
                            .child(
                                div().text_color(cx.theme().muted_foreground).child(
                                    "Applied on the next start; overrides global variables.",
                                ),
                            ),
                    )
                    .footer(
                        DialogFooter::new()
                            .gap_2()
                            .child(
                                Button::new("java-options-cancel")
                                    .cursor_pointer()
                                    .outline()
                                    .label("Cancel")
                                    .on_click(|_, window, cx| window.close_dialog(cx)),
                            )
                            .child(
                                Button::new("java-options-save")
                                    .cursor_pointer()
                                    .primary()
                                    .label("Save")
                                    .on_click(move |_, window, cx| {
                                        if let Some(error) = env_ok.read(cx).error(cx) {
                                            return notify_error(error, window, cx);
                                        }
                                        let opts = crate::config::RunOptions {
                                            env: env_ok.read(cx).vars(cx),
                                            vm_options: vm_ok.read(cx).value().trim().to_string(),
                                            program_args: args_ok
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string(),
                                            profiles: profiles_ok
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string(),
                                        };
                                        let multi = *multi_ok.read(cx);
                                        window.close_dialog(cx);
                                        _ = app_ok.update(cx, |this, cx| {
                                            this.set_java_multi(&group, multi, cx);
                                            this.save_service_options(&group, opts, cx);
                                        });
                                    }),
                            ),
                    ),
                window,
            )
        });
    }

    /// Takes effect on the next start (a running instance keeps its flags).
    pub(super) fn save_service_options(
        &mut self,
        group: &str,
        opts: crate::config::RunOptions,
        cx: &mut Context<Self>,
    ) {
        if opts.is_empty() {
            self.java_service_options.remove(group);
        } else {
            self.java_service_options.insert(group.to_string(), opts);
        }
        self.persist_session(cx);
        cx.notify();
    }

    /// A service's "Allow multiple instances" checkbox (kept per folder / workspace).
    pub(super) fn set_java_multi(&mut self, group: &str, on: bool, cx: &mut Context<Self>) {
        if on {
            self.java_multi_services.insert(group.to_string());
        } else {
            self.java_multi_services.remove(group);
        }
        self.persist_session(cx);
        cx.notify();
    }

    /// A service's "Include in Start all" checkbox (kept per folder / workspace).
    pub(super) fn set_java_start_all(&mut self, group: &str, on: bool, cx: &mut Context<Self>) {
        if on {
            self.java_skip_start_all.remove(group);
        } else {
            self.java_skip_start_all.insert(group.to_string());
        }
        self.persist_session(cx);
        cx.notify();
    }

    /// Stop one running instance (its terminal closes once it has exited).
    pub(super) fn stop_java_task(&mut self, id: usize, cx: &mut Context<Self>) {
        self.terminal
            .update(cx, |term, cx| term.stop_task(id, false, cx));
    }

    /// Stop one instance and start it again.
    pub(super) fn restart_java_task(&mut self, id: usize, cx: &mut Context<Self>) {
        self.terminal
            .update(cx, |term, cx| term.stop_task(id, true, cx));
    }

    /// A task program ended. After a Restart, start the service again with the
    /// same kind of instance (primary / extra).
    pub(super) fn on_task_exited(
        &mut self,
        exited: &TaskExited,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.on_reactor_build_exited(exited, window, cx) || !exited.restart {
            return;
        }
        let Some(index) = self
            .java_services
            .iter()
            .position(|s| s.group_key() == exited.group)
        else {
            return;
        };
        let restart = Restart {
            extra: exited.extra,
            instance: exited.instance,
        };
        self.start_service(index, Some(restart), window, cx);
    }

    /// Show a task's terminal tab.
    pub(super) fn focus_java_task(
        &mut self,
        id: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.terminal.update(cx, |term, cx| {
            term.select_tab(id, window, cx);
            term.show(window, cx);
        });
        cx.notify();
    }

    /// Stop every running task tab (each closes once its program exits).
    pub(super) fn stop_java_tasks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Services still waiting for a build must not start afterwards.
        let mut dropped = Vec::new();
        for queue in self.java_reactors.values_mut() {
            dropped.append(&mut queue.waiting);
            if queue.batch.as_ref().is_some_and(|b| !b.has_tab) {
                dropped.extend(queue.batch.take().into_iter().flat_map(|b| b.services));
            }
        }
        let waiting = dropped.len();
        self.drop_queued(dropped, cx);
        let stopped = self.terminal.update(cx, |term, cx| term.stop_tasks(cx));
        if stopped == 0 && waiting == 0 {
            notify_warning("Nothing is running", window, cx);
        }
    }

    fn launch_task(
        &mut self,
        build: crate::java_tasks::Build,
        mut task: crate::java_tasks::Task,
        launch: Launch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // jdtls writes classes it could not compile into `target/classes`;
        // Maven would keep them. Rebuild from clean so the task does not crash.
        // A reactor checks once for the whole batch (`flush_reactor`).
        if launch.reactor.is_none()
            && build.tool == crate::java_tasks::Tool::Maven
            && !task.args.iter().any(|a| a == "clean")
            && crate::java_tasks::has_error_stubs(&build.root)
        {
            task.args.insert(0, "clean".to_string());
            notify_error_stubs(window, cx);
        }
        self.ensure_jdks();
        let Some(jdk) = self.active_jdk().map(|j| j.home.clone()) else {
            return self.show_jdk_missing(window, cx);
        };
        if let Some(rel) = launch.reactor.clone() {
            let queued = Queued {
                build,
                task,
                rel,
                launch,
            };
            return self.queue_reactor(queued, window, cx);
        }
        let mut command = build.command(&task, Some(&jdk), &self.java_maven);
        crate::java_tasks::apply_env(&mut command, launch.env);
        let spec = TaskSpec {
            title: launch.title.unwrap_or_else(|| build.title(&task)),
            group: launch.group,
            extra: launch.extra,
            instance: launch.instance,
        };
        // Until the tab exists the menu shows the group as starting.
        *self.java_launching.entry(spec.group.clone()).or_default() += 1;
        cx.notify();
        // A wrapper always exists; otherwise make sure the tool is installed
        // before opening a tab that would only say "command not found".
        if build.wrapper {
            return self.spawn_task_tab(build.root, spec, command, window, cx);
        }
        let tool = build.tool_name();
        cx.spawn_in(window, async move |this, window| {
            let found = window
                .background_spawn(async move { crate::java_tasks::tool_on_path(tool) })
                .await;
            this.update_in(window, |this, window, cx| {
                if found {
                    this.spawn_task_tab(build.root, spec, command, window, cx);
                } else {
                    this.finish_launch(&spec.group);
                    cx.notify();
                    notify_tool_missing(tool, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Hold a reactor service until the shared build is done. Everything queued
    /// in this turn (Start all) goes into one build; what arrives while a build
    /// runs goes into the next.
    fn queue_reactor(&mut self, queued: Queued, window: &mut Window, cx: &mut Context<Self>) {
        let root = queued.build.root.clone();
        *self
            .java_launching
            .entry(queued.launch.group.clone())
            .or_default() += 1;
        self.java_reactors
            .entry(root.clone())
            .or_default()
            .waiting
            .push(queued);
        cx.defer_in(window, move |this, window, cx| {
            this.flush_reactor(root, window, cx)
        });
        cx.notify();
    }

    /// Start the next shared build of the reactor at `root`, unless one runs.
    fn flush_reactor(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(queue) = self.java_reactors.get_mut(&root) else {
            return;
        };
        if queue.batch.is_some() || queue.waiting.is_empty() {
            return;
        }
        let services = std::mem::take(&mut queue.waiting);
        queue.batches += 1;
        let id = queue.batches;
        let Some(jdk) = self.active_jdk().map(|j| j.home.clone()) else {
            self.drop_queued(services, cx);
            return self.show_jdk_missing(window, cx);
        };
        let build = services[0].build.clone();
        let clean = crate::java_tasks::has_error_stubs(&root);
        if clean {
            notify_error_stubs(window, cx);
        }
        let mut rels: Vec<&str> = services.iter().map(|s| s.rel.as_str()).collect();
        rels.sort_unstable();
        rels.dedup();
        let mut command = build.reactor_install_command(&rels, clean, Some(&jdk), &self.java_maven);
        let group = format!("reactor-build:{}", root.display());
        let name = root
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let title = format!("Build {name}");
        let env = self.prepare_service_env(&group, &title, None, window, cx);
        crate::java_tasks::apply_env(&mut command, env);
        // Restarts must not pull the user out of the shell they are in.
        let restarts = services.iter().all(|s| s.launch.instance.is_some());
        let spec = TaskSpec {
            title,
            group: group.clone(),
            extra: false,
            instance: restarts.then_some(1),
        };
        if let Some(queue) = self.java_reactors.get_mut(&root) {
            queue.batch = Some(Batch {
                id,
                group,
                services,
                clean,
                has_tab: false,
            });
        }
        if build.wrapper {
            return self.spawn_build_tab(root, id, spec, command, window, cx);
        }
        let tool = build.tool_name();
        cx.spawn_in(window, async move |this, window| {
            let found = window
                .background_spawn(async move { crate::java_tasks::tool_on_path(tool) })
                .await;
            this.update_in(window, |this, window, cx| {
                if found {
                    this.spawn_build_tab(root, id, spec, command, window, cx);
                } else if let Some(batch) = this.take_batch(&root, id) {
                    this.drop_queued(batch.services, cx);
                    notify_tool_missing(tool, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn take_batch(&mut self, root: &Path, id: u64) -> Option<Batch> {
        let queue = self.java_reactors.get_mut(root)?;
        queue.batch.take_if(|b| b.id == id)
    }

    fn spawn_build_tab(
        &mut self,
        root: PathBuf,
        id: u64,
        spec: TaskSpec,
        command: crate::terminal::pty::TerminalCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Stop all may have dropped the batch while the tool was looked up.
        let Some(batch) = self
            .java_reactors
            .get_mut(&root)
            .and_then(|q| q.batch.as_mut())
            .filter(|b| b.id == id)
        else {
            return;
        };
        batch.has_tab = true;
        let result = self.terminal.update(cx, |term, cx| {
            // The log of an earlier failed build.
            term.close_finished(&spec.group, window, cx);
            term.add_task_session(root.clone(), spec, &command, window, cx)
        });
        if let Err(err) = result {
            if let Some(batch) = self.take_batch(&root, id) {
                self.drop_queued(batch.services, cx);
            }
            return notify_error(err, window, cx);
        }
        cx.notify();
    }

    /// Returns whether `exited` was a shared build: start its services when it
    /// succeeded, then build for whatever queued up meanwhile.
    fn on_reactor_build_exited(
        &mut self,
        exited: &TaskExited,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((root, queue)) = self
            .java_reactors
            .iter_mut()
            .find(|(_, q)| q.batch.as_ref().is_some_and(|b| b.group == exited.group))
        else {
            return exited.group.starts_with("reactor-build:");
        };
        let root = root.clone();
        let Some(mut batch) = queue.batch.take() else {
            return true;
        };
        if exited.restart {
            batch.services.append(&mut queue.waiting);
            queue.waiting = batch.services;
        } else if !exited.stopped && exited.code == Some(0) {
            self.start_built(batch, window, cx);
            self.terminal.update(cx, |term, cx| {
                term.close_finished(&exited.group, window, cx)
            });
            window.dispatch_action(Box::new(TerminalTabsChanged), cx);
        } else {
            let count = batch.services.len();
            self.drop_queued(batch.services, cx);
            if !exited.stopped {
                notify_error(
                    format!(
                        "The build failed, so {count} service{} did not start. See the Build tab.",
                        if count == 1 { "" } else { "s" }
                    ),
                    window,
                    cx,
                );
            }
        }
        self.flush_reactor(root, window, cx);
        true
    }

    fn start_built(&mut self, batch: Batch, window: &mut Window, cx: &mut Context<Self>) {
        let Some(jdk) = self.active_jdk().map(|j| j.home.clone()) else {
            self.drop_queued(batch.services, cx);
            return self.show_jdk_missing(window, cx);
        };
        for queued in batch.services {
            let Queued {
                build,
                task,
                rel,
                launch,
            } = queued;
            let mut command =
                build.reactor_run_command(&rel, &task, batch.clean, Some(&jdk), &self.java_maven);
            crate::java_tasks::apply_env(&mut command, launch.env);
            let spec = TaskSpec {
                title: launch.title.unwrap_or_else(|| build.title(&task)),
                group: launch.group,
                extra: launch.extra,
                instance: launch.instance,
            };
            self.spawn_task_tab(build.root, spec, command, window, cx);
        }
    }

    /// Forget launches that will not happen.
    fn drop_queued(&mut self, queued: Vec<Queued>, cx: &mut Context<Self>) {
        for q in queued {
            self.finish_launch(&q.launch.group);
        }
        cx.notify();
    }

    /// The launch of `group` is over (its tab exists, or it failed).
    fn finish_launch(&mut self, group: &str) {
        if let Some(n) = self.java_launching.get_mut(group) {
            *n -= 1;
            if *n == 0 {
                self.java_launching.remove(group);
            }
        }
    }

    fn spawn_task_tab(
        &mut self,
        cwd: PathBuf,
        spec: TaskSpec,
        command: crate::terminal::pty::TerminalCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let group = spec.group.clone();
        let result = self.terminal.update(cx, |term, cx| {
            term.add_task_session(cwd, spec, &command, window, cx)
        });
        self.finish_launch(&group);
        if let Err(err) = result {
            return notify_error(err, window, cx);
        }
        self.persist_session(cx);
        cx.notify();
    }

    /// Plain terminals opened from now on start with the project JDK in
    /// `JAVA_HOME` / `PATH` (shell rc files may still override it; task tabs
    /// export it in the command line and always win).
    pub(super) fn sync_terminal_java_env(&mut self, cx: &mut Context<Self>) {
        let env = match (self.java_project, self.active_jdk()) {
            (true, Some(jdk)) => {
                let home = jdk.home.to_string_lossy().into_owned();
                let path = std::env::var_os("PATH").unwrap_or_default();
                let joined = std::env::join_paths(
                    std::iter::once(jdk.home.join("bin")).chain(std::env::split_paths(&path)),
                )
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
                vec![
                    ("JAVA_HOME".to_string(), home),
                    ("PATH".to_string(), joined),
                ]
            }
            _ => Vec::new(),
        };
        self.terminal.update(cx, |term, _| term.set_shell_env(env));
    }

    /// Dialog: name + Maven/Gradle arguments for a new run configuration.
    pub(super) fn add_run_config(
        &mut self,
        build: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(build) = self.java_builds.get(build).cloned() else {
            return;
        };
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Name, e.g. dev"));
        let args = cx.new(|cx| {
            InputState::new(window, cx).placeholder(match build.tool {
                crate::java_tasks::Tool::Maven => {
                    "Goals, e.g. spring-boot:run -Dspring-boot.run.profiles=dev"
                }
                crate::java_tasks::Tool::Gradle => {
                    "Tasks, e.g. bootRun --args='--spring.profiles.active=dev'"
                }
            })
        });
        name.update(cx, |input, cx| input.focus(window, cx));
        let app = cx.entity().downgrade();
        let root = build.root.clone();
        window.open_dialog(cx, move |dialog, window, _| {
            let app_ok = app.clone();
            let (name_ok, args_ok) = (name.clone(), args.clone());
            let root = root.clone();
            center_dialog(
                dialog
                    .title("New Run Configuration")
                    .child(
                        v_flex()
                            .gap_2()
                            .child(Input::new(&name).w_full().min_w(px(360.)))
                            .child(Input::new(&args).w_full()),
                    )
                    .footer(
                        DialogFooter::new()
                            .gap_2()
                            .child(
                                Button::new("java-config-cancel")
                                    .cursor_pointer()
                                    .outline()
                                    .label("Cancel")
                                    .on_click(|_, window, cx| window.close_dialog(cx)),
                            )
                            .child(
                                Button::new("java-config-save")
                                    .cursor_pointer()
                                    .primary()
                                    .label("Save")
                                    .on_click(move |_, window, cx| {
                                        let name = name_ok.read(cx).value().trim().to_string();
                                        let args = args_ok.read(cx).value().trim().to_string();
                                        if name.is_empty() || args.is_empty() {
                                            return notify_warning(
                                                "Give the configuration a name and arguments",
                                                window,
                                                cx,
                                            );
                                        }
                                        window.close_dialog(cx);
                                        let root = root.clone();
                                        _ = app_ok.update(cx, |this, cx| {
                                            this.save_run_config(name, root, args, cx);
                                        });
                                    }),
                            ),
                    ),
                window,
            )
        });
    }

    /// Maven section → Maven settings…: the user settings file and local repository.
    pub(super) fn edit_maven_options(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let show = |path: &Option<PathBuf>| {
            path.as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        let (settings_text, repo_text) =
            (show(&self.java_maven.settings), show(&self.java_maven.repo));
        let settings = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("~/.m2/settings.xml")
                .default_value(settings_text)
        });
        let repo = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("~/.m2/repository")
                .default_value(repo_text)
        });
        let app = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, window, _| {
            let app_ok = app.clone();
            let (settings_ok, repo_ok) = (settings.clone(), repo.clone());
            center_dialog(
                dialog
                    .title("Maven")
                    .child(
                        v_flex()
                            .gap_2()
                            .child("User settings file (passed as -s)")
                            .child(Input::new(&settings).w_full().min_w(px(420.)))
                            .child("Local repository (passed as -Dmaven.repo.local)")
                            .child(Input::new(&repo).w_full()),
                    )
                    .footer(
                        DialogFooter::new()
                            .gap_2()
                            .child(
                                Button::new("java-maven-cancel")
                                    .cursor_pointer()
                                    .outline()
                                    .label("Cancel")
                                    .on_click(|_, window, cx| window.close_dialog(cx)),
                            )
                            .child(
                                Button::new("java-maven-save")
                                    .cursor_pointer()
                                    .primary()
                                    .label("Save")
                                    .on_click(move |_, window, cx| {
                                        let settings = settings_ok.read(cx).value().to_string();
                                        let repo = repo_ok.read(cx).value().to_string();
                                        window.close_dialog(cx);
                                        _ = app_ok.update(cx, |this, cx| {
                                            this.save_maven_options(&settings, &repo, window, cx);
                                        });
                                    }),
                            ),
                    ),
                window,
            )
        });
    }

    /// Store the Maven options (blank → default). A changed value restarts the
    /// language servers: jdtls only reads them at start-up.
    pub(super) fn save_maven_options(
        &mut self,
        settings: &str,
        repo: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = |text: &str| {
            let text = text.trim();
            (!text.is_empty()).then(|| expand_home(text))
        };
        let new = crate::java_tasks::MavenOptions {
            settings: path(settings),
            repo: path(repo),
        };
        if let Some(file) = &new.settings
            && !file.is_file()
        {
            return notify_warning(
                format!("Maven settings file not found: {}", file.display()),
                window,
                cx,
            );
        }
        if new == self.java_maven {
            return;
        }
        self.java_maven = new;
        self.persist_session(cx);
        self.refresh_java_launch(window, cx);
        if self
            .tabs
            .iter()
            .any(|t| t.language() == Some(Language::Java))
        {
            self.restart_lsp_servers(window, cx);
        }
        notify_success("Maven settings saved", window, cx);
        cx.notify();
    }

    pub(super) fn save_run_config(
        &mut self,
        name: String,
        root: PathBuf,
        args: String,
        cx: &mut Context<Self>,
    ) {
        self.java_runs
            .retain(|r| !(r.root == root && r.name == name));
        self.java_runs
            .push(crate::config::RunConfig { name, root, args });
        self.persist_session(cx);
        cx.notify();
    }

    pub(super) fn remove_run_config(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.java_runs.len() {
            self.java_runs.remove(index);
            self.persist_session(cx);
            cx.notify();
        }
    }
}

/// `~/x` → the home directory's `x`.
fn expand_home(text: &str) -> PathBuf {
    match text.strip_prefix("~/") {
        Some(rest) => dirs::home_dir().map_or_else(|| PathBuf::from(text), |h| h.join(rest)),
        None => PathBuf::from(text),
    }
}

fn notify_error_stubs(window: &mut Window, cx: &mut Context<IsengardApp>) {
    notify_warning(
        "Some classes in target/ were compiled with errors by the Java language server; \
         running `clean` first.",
        window,
        cx,
    );
}

fn notify_tool_missing(tool: &str, window: &mut Window, cx: &mut Context<IsengardApp>) {
    let wrapper = if tool == "mvn" {
        "mvn wrapper:wrapper"
    } else {
        "gradle wrapper"
    };
    notify_error(
        format!("`{tool}` was not found. Install it, or add the project wrapper (`{wrapper}`)."),
        window,
        cx,
    );
}
