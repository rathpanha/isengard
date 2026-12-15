//! Java project structure in the file tree: New ▸ Java type / package /
//! module, copy names, run `main`, and fixing Java sources after a move.
use super::*;
use crate::java_project::{self, JavaKind};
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
        let file = java_project::create_type(dir, kind, typed, self.tab_size_for(dir))?;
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
        let module = java_project::create_module(dir, name, spring, self.tab_size_for(dir))?;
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
