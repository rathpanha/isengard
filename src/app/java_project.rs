//! Java project structure in the file tree: New ▸ Java type / package /
//! module, copy names, run `main`, and fixing Java sources after a move.
use super::*;
use crate::java_project::{self, JavaKind, ModuleTool};
use crate::ui::file_tree::{
    AddAsModule, CopyQualifiedName, CopySourcePath, NewJavaIn, NewModuleIn, NewPackageIn,
    ReloadJavaProject, RunJavaFile,
};

impl IsengardApp {
    pub(super) fn on_new_java_in(
        &mut self,
        action: &NewJavaIn,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.begin_java_edit(
            TreeEditTarget::NewJava {
                parent: action.dir.clone(),
                kind: action.kind,
            },
            window,
            cx,
        );
    }

    pub(super) fn on_new_package_in(
        &mut self,
        action: &NewPackageIn,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.begin_java_edit(
            TreeEditTarget::NewPackage {
                parent: action.0.clone(),
            },
            window,
            cx,
        );
    }

    pub(super) fn on_new_module_in(
        &mut self,
        action: &NewModuleIn,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.begin_java_edit(
            TreeEditTarget::NewModule {
                parent: action.dir.clone(),
                spring: action.spring,
            },
            window,
            cx,
        );
    }

    fn begin_java_edit(
        &mut self,
        target: TreeEditTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let parent = target.creating().map(|(p, _)| p);
        if let Some(dir) = parent.filter(|d| d.is_dir() && self.path_in_workspace(d)) {
            // Make the row's name visible even when the dir is collapsed.
            self.file_tree.refresh_dir(&dir, cx);
            self.begin_tree_edit(target, String::new(), window, cx);
        }
    }

    pub(super) fn create_java_type_in(
        &mut self,
        dir: &Path,
        kind: JavaKind,
        typed: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let file = java_project::create_type(dir, kind, typed)?;
        self.file_tree.set_creating(None, cx);
        self.file_tree.refresh_dir(file.parent().unwrap_or(dir), cx);
        self.file_tree.select_path(&file, cx);
        self.open_file(&file, true, window, cx);
        self.persist_session(cx);
        cx.notify();
        Ok(())
    }

    pub(super) fn create_java_package_in(
        &mut self,
        dir: &Path,
        typed: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let created = java_project::create_package(dir, typed)?;
        self.file_tree.set_creating(None, cx);
        self.file_tree.refresh_dir(dir, cx);
        self.file_tree.select_path(&created, cx);
        self.persist_session(cx);
        cx.notify();
        Ok(())
    }

    pub(super) fn create_java_module_in(
        &mut self,
        dir: &Path,
        name: &str,
        spring: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let module = java_project::create_module(dir, name, spring)?;
        self.file_tree.set_creating(None, cx);
        self.file_tree.refresh_dir(dir, cx);
        self.file_tree.select_path(&module, cx);
        self.persist_session(cx);
        // The parent build file changed: re-read it and let jdtls import.
        self.reload_java_projects(window, cx);
        notify_success(format!("Module \"{name}\" created"), window, cx);
        cx.notify();
        Ok(())
    }

    pub(super) fn on_add_as_module(
        &mut self,
        action: &AddAsModule,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match java_project::add_existing_module(&action.0) {
            Ok(_) => {
                self.reload_java_projects(window, cx);
                notify_success("Added to the parent pom.xml", window, cx);
            }
            Err(err) => notify_error(err, window, cx),
        }
    }

    pub(super) fn on_copy_qualified_name(
        &mut self,
        action: &CopyQualifiedName,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match java_project::qualified_name(&action.0) {
            Some(name) => {
                cx.write_to_clipboard(ClipboardItem::new_string(name));
                notify_success("Qualified name copied", window, cx);
            }
            None => notify_warning("Not inside a Java source root", window, cx),
        }
    }

    pub(super) fn on_copy_source_path(
        &mut self,
        action: &CopySourcePath,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match java_project::source_relative_path(&action.0) {
            Some(path) => {
                cx.write_to_clipboard(ClipboardItem::new_string(path));
                notify_success("Path copied", window, cx);
            }
            None => notify_warning("Not inside a Java source root", window, cx),
        }
    }

    pub(super) fn on_run_java_file(
        &mut self,
        action: &RunJavaFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self
            .java_services
            .iter()
            .position(|s| s.main.file == action.0)
        {
            Some(index) => self.run_java_service(index, window, cx),
            None => {
                // The scan has not found it (yet): read the file itself.
                let service = crate::java_tasks::read_source(&action.0).and_then(|text| {
                    let main = crate::java_tasks::find_main(&action.0, &text)?;
                    Some(crate::java_tasks::Service {
                        spring: text.contains("@SpringBootApplication"),
                        module: crate::java_tasks::nearest_build_dir(
                            &action.0,
                            self.workspace.folders(),
                        ),
                        project: crate::java_tasks::outermost_build_dir(
                            &action.0,
                            self.workspace.folders(),
                        ),
                        test: crate::java_tasks::is_test_source(
                            &action.0,
                            self.workspace.folders(),
                        ),
                        main,
                    })
                });
                match service {
                    Some(service) => {
                        self.java_services.push(service);
                        crate::java_tasks::sort_services(&mut self.java_services);
                        if let Some(index) = self
                            .java_services
                            .iter()
                            .position(|s| s.main.file == action.0)
                        {
                            self.run_java_service(index, window, cx);
                        }
                        self.refresh_java_services(cx);
                    }
                    None => notify_warning("No runnable main method in this file", window, cx),
                }
            }
        }
    }

    pub(super) fn on_reload_java_project(
        &mut self,
        _: &ReloadJavaProject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reload_java_projects(window, cx);
    }

    /// After a tree rename / move: keep `package` lines, imports and uses of
    /// moved `.java` files consistent (off the UI thread).
    pub(super) fn refactor_java_move(
        &mut self,
        from: &Path,
        to: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let moved = java_project::moved_java_files(from, to);
        if moved.is_empty() {
            return;
        }
        let roots = self.workspace.folders().to_vec();
        cx.spawn_in(window, async move |this, window| {
            let changed = window
                .background_spawn(async move { java_project::refactor_moved(&roots, &moved) })
                .await;
            this.update_in(window, |this, window, cx| {
                if !changed.is_empty() {
                    this.refresh_java_services(cx);
                    notify_success(
                        format!("Updated {} Java file(s) for the move", changed.len()),
                        window,
                        cx,
                    );
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }
}

/// Body of the New Java Project dialog; the footer reads it on Create.
struct NewJavaProjectView {
    tool: ModuleTool,
    name: Entity<InputState>,
    group: Entity<InputState>,
    location: Entity<InputState>,
    error: Option<String>,
}

impl Render for NewJavaProjectView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let label = |text: &'static str| div().text_xs().text_color(muted).child(text);
        let maven = self.tool == ModuleTool::Maven;
        v_flex()
            .gap_2()
            .min_w(px(420.))
            .child(label("Build tool"))
            .child(
                ButtonGroup::new("new-java-tool")
                    .outline()
                    .small()
                    .child(
                        Button::new("new-java-maven")
                            .label("Maven")
                            .cursor_pointer()
                            .selected(maven),
                    )
                    .child(
                        Button::new("new-java-gradle")
                            .label("Gradle")
                            .cursor_pointer()
                            .selected(!maven),
                    )
                    .on_click(cx.listener(|this, selected: &Vec<usize>, _, cx| {
                        this.tool = if selected.contains(&1) {
                            ModuleTool::Gradle
                        } else {
                            ModuleTool::Maven
                        };
                        cx.notify();
                    })),
            )
            .child(label("Name"))
            .child(Input::new(&self.name).w_full())
            .child(label("Group"))
            .child(Input::new(&self.group).w_full())
            .child(label("Location"))
            .child(
                h_flex()
                    .gap_2()
                    .child(Input::new(&self.location).flex_1())
                    .child(
                        Button::new("new-java-browse")
                            .outline()
                            .cursor_pointer()
                            .label("Browse…")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.browse(window, cx);
                            })),
                    ),
            )
            .when_some(self.error.clone(), |col, err| {
                col.child(div().text_xs().text_color(cx.theme().danger).child(err))
            })
    }
}

impl NewJavaProjectView {
    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Select Location".into()),
        });
        cx.spawn_in(window, async move |this, window| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(chosen) = paths.into_iter().next() else {
                return;
            };
            this.update_in(window, |this, window, cx| {
                let text = chosen.to_string_lossy().into_owned();
                this.location
                    .update(cx, |input, cx| input.set_value(text, window, cx));
            })
            .ok();
        })
        .detach();
    }
}

impl IsengardApp {
    /// File ▸ / welcome page: pick Maven or Gradle, name it, and create + open it.
    pub(super) fn on_new_java_project(
        &mut self,
        _: &NewJavaProject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_jdks();
        let release = self.active_jdk().map_or(21, |j| j.major);
        let home = dirs::home_dir().unwrap_or_default();
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("my-project"));
        let group = cx.new(|cx| InputState::new(window, cx).default_value("com.example"));
        let location = cx.new(|cx| {
            InputState::new(window, cx).default_value(home.to_string_lossy().into_owned())
        });
        name.update(cx, |input, cx| input.focus(window, cx));
        let view = cx.new(|_| NewJavaProjectView {
            tool: ModuleTool::Maven,
            name,
            group,
            location,
            error: None,
        });
        let app = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, window, _| {
            let (view_ok, app_ok) = (view.clone(), app.clone());
            center_dialog(
                dialog.title("New Java Project").child(view.clone()).footer(
                    DialogFooter::new()
                        .gap_2()
                        .child(
                            Button::new("new-java-cancel")
                                .cursor_pointer()
                                .outline()
                                .label("Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("new-java-create")
                                .cursor_pointer()
                                .primary()
                                .label("Create")
                                .on_click(move |_, window, cx| {
                                    let (tool, name, group, location) = {
                                        let v = view_ok.read(cx);
                                        (
                                            v.tool,
                                            v.name.read(cx).value().to_string(),
                                            v.group.read(cx).value().to_string(),
                                            v.location.read(cx).value().to_string(),
                                        )
                                    };
                                    match java_project::create_project(
                                        Path::new(location.trim()),
                                        &name,
                                        &group,
                                        tool,
                                        release,
                                    ) {
                                        Ok(dir) => {
                                            window.close_dialog(cx);
                                            _ = app_ok.update(cx, |this, cx| {
                                                this.open_folder(&dir, window, cx);
                                            });
                                        }
                                        Err(err) => view_ok.update(cx, |v, cx| {
                                            v.error = Some(err);
                                            cx.notify();
                                        }),
                                    }
                                }),
                        ),
                ),
                window,
            )
        });
    }
}
