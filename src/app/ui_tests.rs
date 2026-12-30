//! Headless UI integration tests: the real `IsengardApp` in a GPUI Kit test
//! window, driven by keystrokes and clicks (`gpui_kit::test`).
//!
//! Imports are explicit (no `gpui_kit::*` glob): with `test-support` on, the
//! glob brings in GPUI's `test` attribute.
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::{
    AppContext as _, Bounds, Entity, InputEvent as _, TestAppContext, WindowBounds, WindowHandle,
    WindowOptions, base::Root, px, size, test::TestWindowExt as _,
};

use super::{AgentPanelEvent, IsengardApp};
use crate::acp::testing::FakeAgent;
use crate::acp::{FileRead, FileWrite};
use crate::config::AppConfig;

struct Harness {
    window: WindowHandle<Root>,
    app: Entity<IsengardApp>,
    // Keeps the fixture files alive for the test's duration.
    dir: tempfile::TempDir,
}

impl Harness {
    fn new(cx: &mut TestAppContext) -> Self {
        let mut config = AppConfig::default();
        // Never launch a real agent (Claude may be installed on the dev box).
        config.agent.command = Some("/nonexistent/isengard-test-agent".into());
        Self::with_config(config, cx)
    }

    fn with_config(config: AppConfig, cx: &mut TestAppContext) -> Self {
        let menu_bar = cx.update(|cx| {
            gpui_kit::init(cx);
            crate::editor::highlights::init();
            super::init(cx);
            crate::menus::init(cx)
        });
        let (window, app) = cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1200.), px(800.)),
                    cx,
                ))),
                ..Default::default()
            };
            let (window, app) = gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| IsengardApp::new(config, None, menu_bar, window, cx))
            })
            .expect("open test window");
            (window.downcast::<Root>().expect("Kit Root"), app)
        });
        Self {
            window,
            app,
            dir: tempfile::tempdir().expect("temp dir"),
        }
    }

    fn file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.dir.path().join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create parent dirs");
        }
        std::fs::write(&path, text).expect("write fixture");
        path
    }

    /// Set the agent composer text and refresh `@` mentions (does not rely on
    /// keyboard focus — `TextareaState::set_value` skips `InputEvent::Change`).
    fn agent_composer(&self, text: &str, cx: &mut TestAppContext) {
        self.with_app(cx, |app, window, cx| {
            let panel = app.agent.clone().expect("agent panel");
            panel.update(cx, |panel, cx| {
                panel.set_composer_text_for_test(text, window, cx);
            });
        });
    }

    fn agent_mention_labels(&self, cx: &mut TestAppContext) -> Vec<String> {
        cx.read(|cx| {
            self.app
                .read(cx)
                .agent
                .as_ref()
                .unwrap()
                .read(cx)
                .mention_labels()
        })
    }

    /// Opens `path` as a pinned tab (focuses its editor, like a double-click).
    fn open(&self, path: &Path, cx: &mut TestAppContext) {
        self.with_app(cx, |app, window, cx| app.open_file(path, true, window, cx));
    }

    fn with_app<R>(
        &self,
        cx: &mut TestAppContext,
        f: impl FnOnce(
            &mut IsengardApp,
            &mut gpui_kit::Window,
            &mut gpui_kit::Context<IsengardApp>,
        ) -> R,
    ) -> R {
        let app = self.app.clone();
        let out = cx
            .update_window(self.window.into(), |_, window, cx| {
                app.update(cx, |app, cx| f(app, window, cx))
            })
            .expect("window alive");
        cx.run_until_parked();
        out
    }

    /// Types into whatever has focus, then lets subscriptions run.
    fn input(&self, text: &str, cx: &mut TestAppContext) {
        cx.update_window(self.window.into(), |_, window, cx| window.input(text, cx))
            .expect("window alive");
        cx.run_until_parked();
    }

    fn press(&self, keys: &'static str, cx: &mut TestAppContext) {
        cx.update_window(self.window.into(), |_, window, cx| window.press(keys, cx))
            .expect("window alive");
        cx.run_until_parked();
    }

    fn click(&self, id: &'static str, cx: &mut TestAppContext) {
        cx.update_window(self.window.into(), |_, window, cx| window.click(id, cx))
            .expect("window alive");
        cx.run_until_parked();
    }

    fn has(&self, id: &'static str, cx: &mut TestAppContext) -> bool {
        cx.update_window(self.window.into(), |_, window, cx| {
            // Observe the current state, not the last frame painted.
            window.render_frame(cx);
            window.try_find(id).is_some()
        })
        .expect("window alive")
    }

    /// `(is_modified, buffer text)` for the tab at `path`, or `None` if closed.
    fn tab(&self, path: &Path, cx: &mut TestAppContext) -> Option<(bool, String)> {
        cx.read(|cx| {
            let app = self.app.read(cx);
            let tab = app.tabs.iter().find(|t| t.path == path)?;
            let text = tab.editor_state()?.read(cx).value().to_string();
            Some((tab.is_modified, text))
        })
    }
}

#[gpui_kit::test]
fn typing_marks_dirty_and_undo_back_to_saved_clears_it(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let path = h.file("a.txt", "hello");
    h.open(&path, cx);
    assert_eq!(h.tab(&path, cx), Some((false, "hello".into())));

    h.input("X", cx);
    assert_eq!(h.tab(&path, cx), Some((true, "Xhello".into())));

    h.press("secondary-z", cx);
    assert_eq!(h.tab(&path, cx), Some((false, "hello".into())));
}

#[gpui_kit::test]
fn save_writes_disk_and_clears_dirty(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let path = h.file("a.txt", "hello");
    h.open(&path, cx);
    h.input("X", cx);

    h.press("secondary-s", cx);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "Xhello");
    assert_eq!(h.tab(&path, cx), Some((false, "Xhello".into())));

    // The saved text is the new baseline: undoing past the save is dirty again.
    h.press("secondary-z", cx);
    assert_eq!(h.tab(&path, cx), Some((true, "hello".into())));
}

#[gpui_kit::test]
fn save_all_saves_the_rest_when_one_file_fails(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let a = h.file("a.txt", "a");
    let b = h.file("b.txt", "b");
    h.open(&a, cx);
    h.input("1", cx);
    h.open(&b, cx);
    h.input("2", cx);

    // `a.txt` becomes a directory, so writing it fails.
    std::fs::remove_file(&a).unwrap();
    std::fs::create_dir(&a).unwrap();

    let after_ran = Rc::new(Cell::new(false));
    let flag = after_ran.clone();
    h.with_app(cx, move |app, window, cx| {
        app.request_save_all(move |_, _, _| flag.set(true), None, window, cx);
    });

    assert_eq!(
        std::fs::read_to_string(&b).unwrap(),
        "2b",
        "b saved past a's failure"
    );
    assert_eq!(h.tab(&b, cx).map(|t| t.0), Some(false));
    assert_eq!(
        h.tab(&a, cx).map(|t| t.0),
        Some(true),
        "failed file stays dirty"
    );
    assert!(
        !after_ran.get(),
        "close/quit/switch must not run after a failure"
    );
}

#[gpui_kit::test]
fn save_all_continues_when_untitled_write_fails_after_dialog(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let root = h.dir.path().to_path_buf();
    h.open_folder(&root, cx);
    let disk = h.file("disk.txt", "disk");
    h.open(&disk, cx);
    h.input("!", cx);

    let untitled = h.with_app(cx, |app, window, cx| {
        app.open_untitled(Some(root.clone()), window, cx);
        app.tabs
            .active()
            .map(|t| t.path.clone())
            .expect("untitled tab")
    });
    h.input("scratch", cx);
    assert!(h.tab(&untitled, cx).is_some_and(|(dirty, _)| dirty));

    // Path that cannot be a file (directory) — same as post-dialog write failure.
    let bad = root.join("not-a-file");
    std::fs::create_dir(&bad).unwrap();

    let after_ran = Rc::new(Cell::new(false));
    let flag = after_ran.clone();
    let untitled_q = untitled.clone();
    let disk_q = disk.clone();
    h.with_app(cx, move |app, window, cx| {
        // Same path as prompt_save_untitled's on_write_fail (skip native picker).
        let mut failures = Vec::new();
        if let Err(err) = app.materialize_untitled(&untitled_q, bad, window, cx) {
            failures.push(format!(
                "{}: {err:#}",
                crate::editor::document::tab_label(&untitled_q)
            ));
        }
        let after: super::AfterSaveAll = Rc::new(move |_, _, _| flag.set(true));
        app.request_save_queue(vec![disk_q], failures, after, None, window, cx);
    });

    assert_eq!(
        std::fs::read_to_string(&disk).unwrap(),
        "!disk",
        "on-disk tab still saves after untitled write failure"
    );
    assert_eq!(h.tab(&disk, cx).map(|t| t.0), Some(false));
    assert!(
        h.tab(&untitled, cx)
            .is_some_and(|(dirty, text)| dirty && text.contains("scratch")),
        "untitled stays open and dirty"
    );
    assert!(!after_ran.get(), "after must not run when any save failed");
}

#[gpui_kit::test]
fn closing_a_clean_tab_needs_no_confirmation(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let path = h.file("a.txt", "hello");
    h.open(&path, cx);

    h.press("secondary-w", cx);
    assert_eq!(h.tab(&path, cx), None);
    assert!(!h.has("dialog-secondary", cx));
}

#[gpui_kit::test]
fn closing_a_dirty_tab_asks_and_dont_save_discards(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let path = h.file("a.txt", "hello");
    h.open(&path, cx);
    h.input("X", cx);

    h.press("secondary-w", cx);
    assert!(
        h.has("dialog-secondary", cx),
        "unsaved-changes dialog is open"
    );
    assert!(h.tab(&path, cx).is_some(), "tab stays open until answered");

    h.click("dialog-secondary", cx);
    assert_eq!(h.tab(&path, cx), None);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "hello",
        "nothing written"
    );
}

#[gpui_kit::test]
fn closing_a_dirty_tab_then_save_writes_and_closes(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let path = h.file("a.txt", "hello");
    h.open(&path, cx);
    h.input("X", cx);

    h.press("secondary-w", cx);
    h.click("dialog-primary", cx);
    assert_eq!(h.tab(&path, cx), None);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "Xhello");
}

impl Harness {
    fn folder(&self, name: &str) -> PathBuf {
        let path = self.dir.path().join(name);
        std::fs::create_dir_all(&path).expect("create folder");
        path
    }

    fn open_folder(&self, path: &Path, cx: &mut TestAppContext) {
        self.with_app(cx, |app, window, cx| app.open_folder(path, window, cx));
    }

    fn agent_visible(&self, cx: &mut TestAppContext) -> bool {
        cx.read(|cx| self.app.read(cx).agent_visible)
    }

    fn agent_event(&self, event: AgentPanelEvent, cx: &mut TestAppContext) {
        self.with_app(cx, |app, window, cx| {
            let panel = app.agent.clone().expect("agent panel");
            app.handle_agent_event(&panel, &event, window, cx);
        });
    }

    fn transcript(&self, cx: &mut TestAppContext) -> Vec<String> {
        cx.read(|cx| {
            let app = self.app.read(cx);
            app.agent
                .as_ref()
                .map(|a| a.read(cx).transcript(cx))
                .unwrap_or_default()
        })
    }

    /// Pump GPUI until `done` holds; the fake agent answers from its own thread.
    fn wait_for(
        &self,
        cx: &mut TestAppContext,
        what: &str,
        done: impl Fn(&mut TestAppContext) -> bool,
    ) {
        for _ in 0..500 {
            cx.run_until_parked();
            if done(cx) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(10));
        }
        panic!("timed out waiting for {what}");
    }

    fn wait_ready(&self, cx: &mut TestAppContext) {
        let app = self.app.clone();
        self.wait_for(cx, "agent ready", move |cx| {
            cx.read(|cx| {
                app.read(cx)
                    .agent
                    .as_ref()
                    .is_some_and(|a| a.read(cx).is_ready())
            })
        });
    }

    fn ask(&self, text: &'static str, cx: &mut TestAppContext) {
        self.input(text, cx);
        self.press("enter", cx);
        let app = self.app.clone();
        let reply = format!("agent: echo: {text}");
        self.wait_for(cx, "agent reply", move |cx| {
            cx.read(|cx| {
                app.read(cx).agent.as_ref().is_some_and(|a| {
                    let a = a.read(cx);
                    a.is_ready() && a.transcript(cx).contains(&reply)
                })
            })
        });
    }

    fn saved_chats(&self, folder: &Path, cx: &mut TestAppContext) -> (Vec<String>, Option<String>) {
        cx.read(|cx| {
            let app = self.app.read(cx);
            let session = app
                .config
                .session(&folder.to_string_lossy())
                .cloned()
                .unwrap_or_default();
            let slot = crate::acp::agent_slot_id(&app.config.agent);
            let state = session.agent_slot(&slot);
            (
                state.chats.into_iter().map(|c| c.id).collect(),
                state.active,
            )
        })
    }
}

#[gpui_kit::test]
fn agent_panel_toggles_and_is_remembered_per_folder(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let a = h.folder("a");
    let b = h.folder("b");
    h.open_folder(&a, cx);
    assert!(!h.agent_visible(cx), "hidden by default");

    h.press("secondary-shift-b", cx);
    assert!(h.agent_visible(cx));
    assert!(h.has("agent-hide", cx));

    h.open_folder(&b, cx);
    assert!(!h.agent_visible(cx), "a new folder starts hidden");
    assert!(!h.has("agent-hide", cx));

    h.open_folder(&a, cx);
    assert!(h.agent_visible(cx), "restored with the folder's session");

    h.press("secondary-shift-b", cx);
    assert!(!h.agent_visible(cx));
}

#[gpui_kit::test]
fn tree_move_relocates_files_and_remaps_open_tabs(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let file = h.file("a.txt", "hello");
    let inner = h.file("dir/inner.txt", "inner");
    let dst = h.folder("dst");
    h.open_folder(h.dir.path(), cx);
    h.open(&file, cx);
    h.open(&inner, cx);

    // File into a folder: moves on disk, open tab follows.
    let moved = dst.join("a.txt");
    let r = h.with_app(cx, |app, w, cx| app.move_path(&file, &dst, w, cx));
    assert!(r.is_ok(), "{r:?}");
    assert!(!file.exists() && moved.exists());
    assert!(h.tab(&moved, cx).is_some() && h.tab(&file, cx).is_none());

    // Folder with an open tab inside.
    let dir = h.dir.path().join("dir");
    let r = h.with_app(cx, |app, w, cx| app.move_path(&dir, &dst, w, cx));
    assert!(r.is_ok(), "{r:?}");
    assert!(h.tab(&dst.join("dir/inner.txt"), cx).is_some());

    // Refusals: into own subtree, name collision, workspace root.
    let moved_dir = dst.join("dir");
    let r = h.with_app(cx, |app, w, cx| app.move_path(&dst, &moved_dir, w, cx));
    assert!(r.is_err());
    h.file("collide/a.txt", "x");
    let collide = h.dir.path().join("collide");
    let r = h.with_app(cx, |app, w, cx| {
        app.move_path(&collide.join("a.txt"), &dst, w, cx)
    });
    assert!(r.is_err());
    let root = h.dir.path().to_path_buf();
    let r = h.with_app(cx, |app, w, cx| app.move_path(&root, &dst, w, cx));
    assert!(r.is_err());
}

#[gpui_kit::test]
fn tree_copy_and_cut_paste(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let file = h.file("a.txt", "hello");
    h.file("dir/inner.txt", "inner");
    let dir = h.dir.path().join("dir");
    let dst = h.folder("dst");
    h.open_folder(h.dir.path(), cx);
    h.open(&file, cx);

    // Paste with an empty clipboard is refused.
    let r = h.with_app(cx, |app, w, cx| app.paste_path(&dst, w, cx));
    assert!(r.is_err());

    // Copy a file into a folder; the source stays and the tab is untouched.
    h.with_app(cx, |app, w, cx| {
        app.set_tree_clipboard(vec![file.clone()], false, w, cx)
    });
    let mark = h.with_app(cx, |app, _, _| {
        app.file_tree.clipboard().map(|(p, cut)| (p.to_vec(), cut))
    });
    assert_eq!(
        mark,
        Some((vec![file.clone()], false)),
        "row is marked as copied"
    );
    let r = h.with_app(cx, |app, w, cx| app.paste_path(&dst, w, cx));
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(std::fs::read_to_string(dst.join("a.txt")).unwrap(), "hello");
    assert!(file.exists() && h.tab(&file, cx).is_some());

    // Pasting again (clipboard survives a copy), and onto a file (→ its parent),
    // never overwrites: names get " copy" / " copy 2".
    let r = h.with_app(cx, |app, w, cx| app.paste_path(&dst.join("a.txt"), w, cx));
    assert!(r.is_ok(), "{r:?}");
    let r = h.with_app(cx, |app, w, cx| app.paste_path(&dst, w, cx));
    assert!(r.is_ok(), "{r:?}");
    assert!(dst.join("a copy.txt").exists() && dst.join("a copy 2.txt").exists());

    // Copy a folder next to itself: deep copy named "dir copy".
    h.with_app(cx, |app, w, cx| {
        app.set_tree_clipboard(vec![dir.clone()], false, w, cx)
    });
    let root = h.dir.path().to_path_buf();
    let r = h.with_app(cx, |app, w, cx| app.paste_path(&root, w, cx));
    assert!(r.is_ok(), "{r:?}");
    assert!(root.join("dir copy/inner.txt").exists() && dir.join("inner.txt").exists());

    // A folder cannot be pasted into itself.
    let r = h.with_app(cx, |app, w, cx| app.paste_path(&dir, w, cx));
    assert!(r.is_err());

    // Cut + paste moves (open tab follows) and empties the clipboard.
    h.with_app(cx, |app, w, cx| {
        app.set_tree_clipboard(vec![file.clone()], true, w, cx)
    });
    let r = h.with_app(cx, |app, w, cx| app.paste_path(&dir, w, cx));
    assert!(r.is_ok(), "{r:?}");
    assert!(!file.exists() && dir.join("a.txt").exists());
    assert!(h.tab(&dir.join("a.txt"), cx).is_some());
    assert!(h.with_app(cx, |app, _, _| app.file_tree.clipboard().is_none()));
    let r = h.with_app(cx, |app, w, cx| app.paste_path(&dir, w, cx));
    assert!(r.is_err(), "clipboard is spent after a cut paste");

    // Pasting a cut into its own folder is a quiet no-op.
    h.with_app(cx, |app, w, cx| {
        app.set_tree_clipboard(vec![dir.join("a.txt")], true, w, cx)
    });
    let r = h.with_app(cx, |app, w, cx| app.paste_path(&dir, w, cx));
    assert!(r.is_ok() && dir.join("a.txt").exists());

    // Workspace roots cannot be cut: the clipboard keeps its previous entry.
    h.with_app(cx, |app, w, cx| {
        app.set_tree_clipboard(vec![root.clone()], true, w, cx)
    });
    let r = h.with_app(cx, |app, w, cx| app.paste_path(&dst, w, cx));
    assert!(r.is_err(), "still the earlier cut, which collides in dst");
    assert!(root.exists() && !dst.join(root.file_name().unwrap()).exists());
}

#[gpui_kit::test]
fn tree_multi_select_acts_on_every_marked_row(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let a = h.file("a.txt", "a");
    let b = h.file("b.txt", "b");
    let c = h.file("c.txt", "c");
    let dst = h.folder("dst");
    h.open_folder(h.dir.path(), cx);

    // Ctrl-click a, then b: both marked; a plain click clears them.
    h.with_app(cx, |app, w, cx| {
        // A real Ctrl-click moves the selection to `b` first, handing over `a`.
        app.file_tree.select_path(&b, cx);
        let click = crate::ui::file_tree::ToggleMark {
            path: b.clone(),
            prev: Some(a.clone()),
        };
        app.on_toggle_mark(&click, w, cx);
    });
    let targets = h.with_app(cx, |app, _, cx| app.file_tree.selection_targets(cx));
    assert_eq!(targets.len(), 2, "{targets:?}");
    // The workspace root never joins the selection.
    let root = h.dir.path().to_path_buf();
    h.with_app(cx, |app, w, cx| {
        let click = crate::ui::file_tree::ToggleMark {
            path: root.clone(),
            prev: None,
        };
        app.on_toggle_mark(&click, w, cx)
    });
    let targets = h.with_app(cx, |app, _, cx| app.file_tree.selection_targets(cx));
    assert_eq!(targets.len(), 2);

    // Cut both, paste into a folder: both move.
    let marked = h.with_app(cx, |app, _, cx| app.file_tree.selection_targets(cx));
    h.with_app(cx, |app, w, cx| app.set_tree_clipboard(marked, true, w, cx));
    let r = h.with_app(cx, |app, w, cx| app.paste_path(&dst, w, cx));
    assert!(r.is_ok(), "{r:?}");
    assert!(dst.join("a.txt").exists() && dst.join("b.txt").exists());
    assert!(!a.exists() && !b.exists() && c.exists());

    // Delete several at once (c plus the pasted a).
    h.with_app(cx, |app, w, cx| {
        app.file_tree.clear_marks(cx);
        app.file_tree.select_path(&dst.join("a.txt"), cx);
        let click = crate::ui::file_tree::ToggleMark {
            path: dst.join("a.txt"),
            prev: Some(c.clone()),
        };
        app.on_toggle_mark(&click, w, cx);
    });
    let targets = h.with_app(cx, |app, _, cx| app.file_tree.selection_targets(cx));
    h.with_app(cx, |app, w, cx| app.delete_paths(&targets, w, cx));
    assert!(!c.exists() && !dst.join("a.txt").exists() && dst.join("b.txt").exists());
}

#[test]
fn top_level_folds_nested_paths_into_their_folder() {
    use crate::ui::file_tree::top_level;
    use std::path::PathBuf;
    let paths: Vec<PathBuf> = ["/w/d", "/w/d/x.txt", "/w/y.txt", "/w/dd"]
        .iter()
        .map(PathBuf::from)
        .collect();
    let top = top_level(&paths);
    assert_eq!(
        top,
        ["/w/d", "/w/y.txt", "/w/dd"]
            .iter()
            .map(PathBuf::from)
            .collect::<Vec<_>>()
    );
}

#[test]
fn reorder_allowed_skips_noop_drops() {
    use crate::ui::file_tree::reorder_allowed;
    use std::path::{Path, PathBuf};
    let roots: Vec<PathBuf> = ["/a", "/b", "/c"].iter().map(PathBuf::from).collect();
    assert!(reorder_allowed(
        &roots,
        Path::new("/c"),
        Some(Path::new("/a"))
    ));
    assert!(reorder_allowed(&roots, Path::new("/a"), None));
    assert!(!reorder_allowed(&roots, Path::new("/c"), None));
    assert!(!reorder_allowed(
        &roots,
        Path::new("/a"),
        Some(Path::new("/b"))
    ));
    assert!(!reorder_allowed(
        &roots,
        Path::new("/a"),
        Some(Path::new("/a"))
    ));
}

#[test]
fn move_allowed_rejects_noop_and_cyclic_moves() {
    use crate::ui::file_tree::move_allowed;
    use std::path::Path;
    assert!(move_allowed(Path::new("/w/a.txt"), Path::new("/w/dst")));
    assert!(!move_allowed(Path::new("/w/a"), Path::new("/w/a")));
    assert!(!move_allowed(Path::new("/w/a"), Path::new("/w/a/b")));
    assert!(!move_allowed(Path::new("/w/a/x.txt"), Path::new("/w/a")));
}

#[gpui_kit::test]
fn agent_reads_unsaved_buffer_and_writes_reload_the_tab(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let path = h.file("a.txt", "one\ntwo\nthree\n");
    h.open_folder(h.dir.path(), cx);
    h.open(&path, cx);
    h.input("X", cx);

    let (reply, answer) = flume::bounded(1);
    h.agent_event(
        AgentPanelEvent::ReadFile(FileRead {
            path: path.clone(),
            line: Some(1),
            limit: Some(1),
            reply,
        }),
        cx,
    );
    assert_eq!(
        answer.try_recv().unwrap(),
        Ok("Xone\n".into()),
        "open buffer wins over disk"
    );

    let (reply, answer) = flume::bounded(1);
    h.agent_event(
        AgentPanelEvent::WriteFile(FileWrite {
            path: path.clone(),
            content: "agent\n".into(),
            reply,
        }),
        cx,
    );
    assert_eq!(answer.try_recv().unwrap(), Ok(()));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "agent\n");
    assert_eq!(
        h.tab(&path, cx),
        Some((false, "agent\n".into())),
        "tab shows saved agent text"
    );

    let (reply, answer) = flume::bounded(1);
    h.agent_event(
        AgentPanelEvent::ReadFile(FileRead {
            path: PathBuf::from("relative.txt"),
            line: None,
            limit: None,
            reply,
        }),
        cx,
    );
    assert!(
        answer.try_recv().unwrap().is_err(),
        "relative paths are rejected"
    );
}

#[gpui_kit::test]
fn agent_writes_show_file_change_summary(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let path = h.file("notes.txt", "alpha\nbeta\n");
    h.open_folder(h.dir.path(), cx);
    h.press("secondary-shift-b", cx);

    let (reply, answer) = flume::bounded(1);
    h.agent_event(
        AgentPanelEvent::WriteFile(FileWrite {
            path: path.clone(),
            content: "alpha\nBETA\ngamma\n".into(),
            reply,
        }),
        cx,
    );
    assert_eq!(answer.try_recv().unwrap(), Ok(()));

    let panel = cx.read(|cx| h.app.read(cx).agent.clone()).unwrap();
    panel.update(cx, |panel, cx| panel.flush_file_changes_for_test(cx));
    let summary = cx.read(|cx| panel.read(cx).file_change_summaries_for_test());
    assert_eq!(summary, vec![("notes.txt".into(), 2, 1, false)]);
}

#[gpui_kit::test]
fn agent_tool_runs_collapse_into_one_card(cx: &mut TestAppContext) {
    use agent_client_protocol::schema::v1::{SessionUpdate, ToolCall};

    let h = Harness::new(cx);
    h.open_folder(h.dir.path(), cx);
    h.press("secondary-shift-b", cx);
    let panel = cx.read(|cx| h.app.read(cx).agent.clone()).unwrap();
    let tool =
        |id: &str| SessionUpdate::ToolCall(ToolCall::new(id.to_string(), format!("run {id}")));

    panel.update(cx, |panel, cx| {
        panel.seed_chat_session_for_test("chat-1");
        panel.push_user_for_test("go", cx);
        panel.apply_update_for_test(tool("t1"), cx);
        // One tool alone is still an ordinary row.
        assert!(panel.tool_runs_for_test().is_empty());
        panel.apply_update_for_test(tool("t2"), cx);
        panel.apply_update_for_test(tool("t3"), cx);
        // user bubble is entry 0; tools are 1..=3.
        assert_eq!(panel.tool_runs_for_test(), vec![(1, 3)]);
        // Collapsed by default; the header click opens, a second closes.
        assert!(panel.toggle_tool_group_for_test(1, cx));
        assert!(!panel.toggle_tool_group_for_test(1, cx));
    });
}

#[gpui_kit::test]
fn agent_file_change_cards_survive_transcript_reload(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let path = h.file("notes.txt", "alpha\nbeta\n");
    h.open_folder(h.dir.path(), cx);
    h.press("secondary-shift-b", cx);

    let panel = cx.read(|cx| h.app.read(cx).agent.clone()).unwrap();
    panel.update(cx, |panel, cx| {
        panel.seed_chat_session_for_test("chat-1");
        panel.push_user_for_test("please edit", cx);
    });

    let (reply, answer) = flume::bounded(1);
    h.agent_event(
        AgentPanelEvent::WriteFile(FileWrite {
            path: path.clone(),
            content: "alpha\nBETA\ngamma\n".into(),
            reply,
        }),
        cx,
    );
    assert_eq!(answer.try_recv().unwrap(), Ok(()));

    panel.update(cx, |panel, cx| panel.flush_file_changes_for_test(cx));
    assert_eq!(
        cx.read(|cx| panel.read(cx).file_change_summaries_for_test()),
        vec![("notes.txt".into(), 2, 1, false)]
    );
    assert_eq!(
        cx.read(|cx| panel.read(cx).chats()[0].file_changes.len()),
        1
    );

    // Cold-start race: SessionOpened can restore before replay User bubbles.
    panel.update(cx, |panel, cx| {
        panel.clear_entries_for_test(cx);
        panel.restore_file_change_cards_for_test(cx);
        assert_eq!(panel.file_change_card_count_for_test(), 0);
        panel.push_user_for_test("please edit", cx);
        panel.restore_file_change_cards_for_test(cx);
    });
    assert_eq!(
        cx.read(|cx| panel.read(cx).file_change_card_count_for_test()),
        1
    );
    assert_eq!(
        cx.read(|cx| panel.read(cx).file_change_summaries_for_test()),
        vec![("notes.txt".into(), 2, 1, false)]
    );

    // The splice adds a row; the transcript list must count it, or the newest
    // replies are cut off after a restart.
    panel.update(cx, |panel, cx| {
        panel.push_user_for_test("and then?", cx);
        panel.restore_file_change_cards_for_test(cx);
    });
    let (entries, rows) = cx.read(|cx| panel.read(cx).row_counts_for_test(cx));
    assert_eq!(entries, rows, "transcript list shows every entry");
}

#[gpui_kit::test]
fn agent_file_change_card_drops_discarded_paths(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let path = h.file("notes.txt", "alpha\nbeta\n");
    h.open_folder(h.dir.path(), cx);
    h.press("secondary-shift-b", cx);

    let panel = cx.read(|cx| h.app.read(cx).agent.clone()).unwrap();
    panel.update(cx, |panel, cx| {
        panel.seed_chat_session_for_test("chat-1");
        panel.push_user_for_test("edit", cx);
    });
    let (reply, answer) = flume::bounded(1);
    h.agent_event(
        AgentPanelEvent::WriteFile(FileWrite {
            path: path.clone(),
            content: "alpha\nBETA\n".into(),
            reply,
        }),
        cx,
    );
    assert_eq!(answer.try_recv().unwrap(), Ok(()));
    panel.update(cx, |panel, cx| panel.flush_file_changes_for_test(cx));
    assert!(
        !cx.read(|cx| panel.read(cx).file_change_summaries_for_test())
            .is_empty()
    );

    panel.update(cx, |panel, cx| {
        panel.note_discarded_paths(std::slice::from_ref(&path), cx);
    });
    assert!(
        cx.read(|cx| panel.read(cx).file_change_summaries_for_test())
            .is_empty(),
        "discard should clear the card rows"
    );
    assert!(
        cx.read(|cx| panel.read(cx).chats()[0].file_changes.is_empty()),
        "persisted cards should drop emptied turns"
    );
}

#[gpui_kit::test]
fn agent_edit_tool_without_write_rpc_shows_file_summary(cx: &mut TestAppContext) {
    use agent_client_protocol::schema::v1::ToolCallStatus;

    let h = Harness::new(cx);
    let path = h.file("readme.md", "hello\n");
    h.open_folder(h.dir.path(), cx);
    h.press("secondary-shift-b", cx);

    let panel = cx.read(|cx| h.app.read(cx).agent.clone()).unwrap();
    // Pending snapshots baseline before the agent writes on disk.
    panel.update(cx, |panel, cx| {
        panel.note_edit_tool_for_test(&path, ToolCallStatus::Pending, cx);
    });
    std::fs::write(&path, "hello\n(test)\n").unwrap();
    panel.update(cx, |panel, cx| {
        panel.note_edit_tool_for_test(&path, ToolCallStatus::Completed, cx);
        panel.flush_file_changes_for_test(cx);
    });
    let summary = cx.read(|cx| panel.read(cx).file_change_summaries_for_test());
    assert_eq!(summary, vec![("readme.md".into(), 1, 0, false)]);
}

#[gpui_kit::test]
fn agent_turn_end_refreshes_stale_push_badge(cx: &mut TestAppContext) {
    // `git push` only updates `.git` (ignored by FS watch) and leaves no
    // worktree file delta — turn-end must still refresh so Push(N) clears.
    let h = Harness::new(cx);
    let root = h.dir.path().to_path_buf();
    assert!(
        std::process::Command::new("git")
            .args(["init"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    let _ = std::process::Command::new("git")
        .args(["config", "user.email", "test@example.com"])
        .current_dir(&root)
        .status();
    let _ = std::process::Command::new("git")
        .args(["config", "user.name", "Test"])
        .current_dir(&root)
        .status();
    h.file("tracked.txt", "ok\n");
    assert!(
        std::process::Command::new("git")
            .args(["add", "."])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        std::process::Command::new("git")
            .args(["commit", "-m", "init"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );

    h.open_folder(&root, cx);
    h.press("secondary-shift-b", cx);
    h.with_app(cx, |app, window, cx| {
        app.sidebar_view = super::SidebarView::Git;
        app.sidebar_visible = true;
        app.git.update(cx, |git, cx| {
            git.seed_repo_status_for_test(root.clone(), ("proj", "main"), (2, 0), &[], window, cx);
        });
        cx.notify();
    });
    assert_eq!(
        cx.read(|cx| h.app.read(cx).git.read(cx).ahead_behind_for_test()),
        Some((2, 0)),
        "stale Push(2) seeded"
    );

    let panel = cx.read(|cx| h.app.read(cx).agent.clone()).unwrap();
    panel.update(cx, |panel, cx| {
        panel.begin_turn_file_tracking_for_test();
        panel.flush_file_changes_for_test(cx);
    });
    h.wait_for(cx, "Push badge cleared by turn-end refresh", |cx| {
        cx.read(|cx| h.app.read(cx).git.read(cx).ahead_behind_for_test() == Some((0, 0)))
    });
}

#[gpui_kit::test]
fn agent_shell_style_git_edits_show_file_summary(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let root = h.dir.path().to_path_buf();
    h.file("tracked.txt", "old\n");
    h.file("doomed.txt", "x\n");
    // Shell-style agent edits only show up via git worktree delta.
    assert!(
        std::process::Command::new("git")
            .args(["init"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    let _ = std::process::Command::new("git")
        .args(["config", "user.email", "test@example.com"])
        .current_dir(&root)
        .status();
    let _ = std::process::Command::new("git")
        .args(["config", "user.name", "Test"])
        .current_dir(&root)
        .status();
    assert!(
        std::process::Command::new("git")
            .args(["add", "."])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        std::process::Command::new("git")
            .args(["commit", "-m", "init"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );

    h.open_folder(&root, cx);
    h.press("secondary-shift-b", cx);
    let panel = cx.read(|cx| h.app.read(cx).agent.clone()).unwrap();
    panel.update(cx, |panel, _cx| panel.begin_turn_file_tracking_for_test());

    std::fs::write(root.join("tmp-test.txt"), "tmp\n").unwrap();
    std::fs::write(root.join("tracked.txt"), "old\nnew\n").unwrap();
    std::fs::remove_file(root.join("doomed.txt")).unwrap();

    panel.update(cx, |panel, cx| panel.flush_file_changes_for_test(cx));
    let summary = cx.read(|cx| panel.read(cx).file_change_summaries_for_test());
    let names: Vec<_> = summary.iter().map(|(n, _, _, _)| n.as_str()).collect();
    assert!(names.contains(&"tmp-test.txt"), "{summary:?}");
    assert!(names.contains(&"tracked.txt"), "{summary:?}");
    assert!(names.contains(&"doomed.txt"), "{summary:?}");
}

#[gpui_kit::test]
fn agent_at_mention_shows_workspace_files(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    h.file("alpha.rs", "a\n");
    h.file("beta.rs", "b\n");
    h.open_folder(h.dir.path(), cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);

    h.agent_composer("@", cx);
    let labels = h.agent_mention_labels(cx);
    assert!(
        !labels.is_empty(),
        "mention menu populated on @: {labels:?}"
    );
    assert!(
        labels
            .iter()
            .any(|l| l == "alpha.rs" || l.ends_with("alpha.rs")),
        "root files listed: {labels:?}"
    );
    assert!(
        h.has("agent-mention-menu", cx) || h.has("agent-mention-0", cx),
        "menu in tree"
    );

    h.agent_composer("@alp", cx);
    let labels = h.agent_mention_labels(cx);
    assert!(
        labels.iter().any(|l| l.contains("alpha")),
        "filtered: {labels:?}"
    );
    assert!(
        !labels.iter().any(|l| l.contains("beta")),
        "filtered out beta: {labels:?}"
    );
}

/// Nested folders must appear on empty `@` and when filtering by the nested name.
#[gpui_kit::test]
fn agent_at_mention_finds_nested_folders(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    h.folder("src/agent");
    h.file("src/agent/mod.rs", "// agent\n");
    h.file("README.md", "hi\n");
    h.open_folder(h.dir.path(), cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);

    h.agent_composer("@", cx);
    let labels = h.agent_mention_labels(cx);
    assert!(
        labels.iter().any(|l| l == "src" || l.ends_with("/src")),
        "root folder src: {labels:?}"
    );
    assert!(
        labels
            .iter()
            .any(|l| l == "src/agent" || l.ends_with("/src/agent")),
        "nested folder src/agent on empty @: {labels:?}"
    );

    h.agent_composer("@agent", cx);
    let labels = h.agent_mention_labels(cx);
    assert!(
        labels
            .iter()
            .any(|l| l.contains("src/agent") || l.ends_with("agent")),
        "filter 'agent' must hit nested folder, got {labels:?}"
    );

    h.agent_composer("@src/agent", cx);
    let labels = h.agent_mention_labels(cx);
    assert!(
        labels.iter().any(|l| l.contains("src/agent")),
        "filter 'src/agent' must hit nested folder, got {labels:?}"
    );
}

/// Multi-root workspace: `@royal5g-system` must hit that root (not "No matches").
#[gpui_kit::test]
fn agent_at_mention_matches_multi_root_folder(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    let graph = h.folder("royal5g-graph");
    let system = h.folder("royal5g-system");
    std::fs::write(system.join("note.md"), "x\n").unwrap();
    h.open_folder(&graph, cx);
    h.with_app(cx, |app, window, cx| {
        app.add_folders(std::slice::from_ref(&system), window, cx);
    });
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);

    h.agent_composer("@", cx);
    let labels = h.agent_mention_labels(cx);
    assert!(
        labels.iter().any(|l| l == "royal5g-system"),
        "empty @ lists workspace roots: {labels:?}"
    );

    h.agent_composer("@royal5g-system", cx);
    let labels = h.agent_mention_labels(cx);
    assert!(
        labels.iter().any(|l| l == "royal5g-system"),
        "filter must match workspace root, got {labels:?}"
    );

    h.agent_composer("@note", cx);
    let labels = h.agent_mention_labels(cx);
    assert!(
        labels.iter().any(|l| l.contains("note")),
        "search inside non-primary root must work, got {labels:?}"
    );
}

#[gpui_kit::test]
fn reordering_roots_changes_the_agents_primary_folder(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    let first = h.folder("first");
    let second = h.folder("second");
    h.open_folder(&first, cx);
    h.with_app(cx, |app, window, cx| {
        app.add_folders(std::slice::from_ref(&second), window, cx);
    });
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);

    let agent_roots = |h: &Harness, cx: &mut TestAppContext| -> Vec<PathBuf> {
        cx.read(|cx| {
            let app = h.app.read(cx);
            app.agent
                .as_ref()
                .unwrap()
                .read(cx)
                .roots_for_test()
                .to_vec()
        })
    };
    assert_eq!(agent_roots(&h, cx), [first.clone(), second.clone()]);

    // Drag `second` onto `first` → it becomes the primary folder.
    let action = crate::ui::file_tree::ReorderRoot {
        folder: second.clone(),
        before: Some(first.clone()),
    };
    h.with_app(cx, |app, window, cx| {
        app.on_reorder_root(&action, window, cx)
    });
    assert_eq!(agent_roots(&h, cx), [second.clone(), first.clone()]);
    let ws = cx.read(|cx| h.app.read(cx).workspace.folders().to_vec());
    assert_eq!(ws, [second, first]);
}

#[gpui_kit::test]
fn agent_at_mention_is_visual_token_not_path_or_attach_chip(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    h.file("note.rs", "fn main() {}\n");
    h.open_folder(h.dir.path(), cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);

    h.agent_composer("@note", cx);
    h.with_app(cx, |app, window, cx| {
        let panel = app.agent.clone().expect("agent");
        panel.update(cx, |panel, cx| panel.confirm_mention_for_test(window, cx));
    });
    let (attach, mentions) = cx.read(|cx| {
        let panel = h.app.read(cx).agent.as_ref().unwrap().read(cx);
        (
            panel.attachment_labels(),
            panel.prompt_mention_names_for_test(cx),
        )
    });
    assert!(
        attach.is_empty(),
        "paperclip chip row stays empty, got {attach:?}"
    );
    assert_eq!(
        mentions,
        ["note.rs"],
        "mention is an inline token inside the prompt"
    );
}

#[gpui_kit::test]
fn agent_user_bubble_keeps_inline_mention_position(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    h.file("note.rs", "fn main() {}\n");
    h.open_folder(h.dir.path(), cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);

    h.agent_composer("see @note", cx);
    h.with_app(cx, |app, window, cx| {
        let panel = app.agent.clone().expect("agent");
        panel.update(cx, |panel, cx| panel.confirm_mention_for_test(window, cx));
    });
    h.press("enter", cx);
    let app = h.app.clone();
    h.wait_for(cx, "user bubble", move |cx| {
        cx.read(|cx| {
            app.read(cx)
                .agent
                .as_ref()
                .is_some_and(|a| !a.read(cx).last_user_refs_for_test().is_empty())
        })
    });
    let refs = cx.read(|cx| {
        h.app
            .read(cx)
            .agent
            .as_ref()
            .unwrap()
            .read(cx)
            .last_user_refs_for_test()
    });
    assert_eq!(
        refs,
        [("note.rs".to_owned(), Some(3))],
        "chip sits after \"see\", not trailing"
    );
}

#[gpui_kit::test]
fn agent_attach_path_adds_chip_and_picker_button_exists(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    let path = h.file("note.rs", "fn main() {}\n");
    h.open_folder(h.dir.path(), cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);

    assert!(h.has("agent-attach-file", cx), "disk picker button");
    h.agent_event(AgentPanelEvent::AttachPath(path), cx);
    let labels = cx.read(|cx| {
        h.app
            .read(cx)
            .agent
            .as_ref()
            .unwrap()
            .read(cx)
            .attachment_labels()
    });
    assert_eq!(labels, ["note.rs"]);
}

#[gpui_kit::test]
fn lightbulb_shows_on_the_cursor_line_of_a_reported_problem(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let path = h.file(
        "Sub.java",
        "package a;\n\npublic class Sub extends Base {\n}\n",
    );
    h.open_folder(h.dir.path(), cx);
    h.open(&path, cx);
    // Paint once so the editor has a layout, then park the cursor on line 3.
    assert!(!h.has("code-action-bulb", cx), "no problem reported yet");
    h.with_app(cx, |app, window, cx| {
        let state = app
            .tabs
            .active()
            .and_then(|t| t.editor_state())
            .unwrap()
            .clone();
        let offset = "package a;\n\npublic class Sub".len();
        state.update(cx, |editor, cx| {
            editor.set_selected_range(offset..offset, cx)
        });
        window.refresh();
    });
    assert!(!h.has("code-action-bulb", cx), "no problem reported yet");

    let uri = crate::lsp::uri::path_to_uri(&path).unwrap();
    let range = |line| {
        lsp_types::Range::new(
            lsp_types::Position::new(line, 0),
            lsp_types::Position::new(line, 5),
        )
    };
    crate::lsp::remember_diagnostics(
        &uri,
        &[lsp_types::Diagnostic {
            range: range(2),
            ..Default::default()
        }],
    );
    h.with_app(cx, |_, _, cx| cx.notify()); // what a diagnostics event does
    h.has("code-action-bulb", cx); // repaint so the layout is current
    assert!(h.has("code-action-bulb", cx), "bulb on the problem line");

    crate::lsp::remember_diagnostics(
        &uri,
        &[lsp_types::Diagnostic {
            range: range(0),
            ..Default::default()
        }],
    );
    h.with_app(cx, |_, _, cx| cx.notify());
    assert!(!h.has("code-action-bulb", cx), "problem is on another line");
}

#[gpui_kit::test]
fn agent_ctrl_l_attaches_editor_selection(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    let path = h.file("note.rs", "line one\nline two\nline three\n");
    h.open_folder(h.dir.path(), cx);
    h.open(&path, cx);
    // Drive the action (same as ⌘L / Ctrl+L). Kit keystroke dispatch for
    // `secondary-l` has been unreliable on GitHub's Ubuntu runners; the
    // binding + menu still call `on_add_selection_to_agent`.
    h.with_app(cx, |app, window, cx| {
        let state = app
            .tabs
            .active()
            .and_then(|t| t.editor_state())
            .expect("editor")
            .clone();
        // Select "line two\n" (bytes after first newline through second).
        let start = "line one\n".len();
        let end = "line one\nline two\n".len();
        state.update(cx, |editor, cx| {
            editor.set_selected_range(start..end, cx);
            editor.focus(window, cx);
        });
        app.on_add_selection_to_agent(&super::AddSelectionToAgent, window, cx);
    });
    let labels = cx.read(|cx| {
        let app = h.app.read(cx);
        assert!(app.agent_visible, "agent panel opens");
        app.agent.as_ref().unwrap().read(cx).attachment_labels()
    });
    assert_eq!(labels, ["note.rs:2"]);
}

#[gpui_kit::test]
fn agent_attach_image_path_is_image_chip_not_file(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    let png: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8,
        0xCF, 0xC0, 0x00, 0x00, 0x00, 0x03, 0x00, 0x01, 0x00, 0x05, 0xFE, 0x02, 0xFE, 0x00, 0x00,
        0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    let a = h.dir.path().join("a.png");
    let b = h.dir.path().join("b.png");
    std::fs::write(&a, png).unwrap();
    std::fs::write(&b, png).unwrap();
    h.open_folder(h.dir.path(), cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);

    h.agent_event(AgentPanelEvent::AttachPath(a), cx);
    h.agent_event(AgentPanelEvent::AttachPath(b), cx);
    let labels = cx.read(|cx| {
        h.app
            .read(cx)
            .agent
            .as_ref()
            .unwrap()
            .read(cx)
            .attachment_labels()
    });
    assert_eq!(labels, ["a.png", "b.png"]);
}

#[gpui_kit::test]
fn agent_ctrl_n_starts_new_chat(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    h.open_folder(h.dir.path(), cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);
    h.ask("hello", cx);
    assert_eq!(h.transcript(cx), ["you: hello", "agent: echo: hello"]);
    let tabs_before = cx.read(|cx| h.app.read(cx).tabs.len());
    // Composer was focused on panel open; ask() types into it — keep focus.
    h.with_app(cx, |app, window, cx| {
        let panel = app.agent.clone().expect("agent");
        panel.update(cx, |panel, cx| {
            panel
                .input()
                .update(cx, |input, cx| input.focus(window, cx));
        });
    });
    h.press("secondary-n", cx);
    h.wait_ready(cx);
    assert!(
        h.transcript(cx).is_empty(),
        "Ctrl/Cmd+N in composer must open a new chat"
    );
    assert_eq!(
        cx.read(|cx| h.app.read(cx).tabs.len()),
        tabs_before,
        "must not create an Untitled editor tab"
    );
}

#[gpui_kit::test]
fn agent_config_row_survives_new_chat_open(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    h.open_folder(h.dir.path(), cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);
    assert!(cx.read(|cx| {
        h.app
            .read(cx)
            .agent
            .as_ref()
            .unwrap()
            .read(cx)
            .has_composer_config_for_test()
    }));
    // New chat goes Opening with prior config_options kept — no row collapse.
    h.with_app(cx, |app, window, cx| {
        let panel = app.agent.clone().expect("agent");
        panel.update(cx, |panel, cx| {
            panel.new_chat_for_test(window, cx);
            assert!(
                panel.has_composer_config_for_test(),
                "config row must stay mounted while Opening"
            );
        });
    });
    h.wait_ready(cx);
    assert!(cx.read(|cx| {
        h.app
            .read(cx)
            .agent
            .as_ref()
            .unwrap()
            .read(cx)
            .has_composer_config_for_test()
    }));
}

#[gpui_kit::test]
fn agent_shows_context_placeholder_before_prompt(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    h.open_folder(h.dir.path(), cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);
    // No turn yet — Claude would not have sent usage_update; we seed size.
    h.wait_for(cx, "context placeholder", |cx| {
        cx.read(|cx| {
            h.app
                .read(cx)
                .agent
                .as_ref()
                .is_some_and(|a| a.read(cx).context_usage_label().as_deref() == Some("— / 200K"))
        })
    });
}

#[gpui_kit::test]
fn agent_mode_hides_auto_when_model_too_old(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    h.open_folder(h.dir.path(), cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);
    // Default fake model is Sonnet 4.5 — Claude Auto needs 4.6+.
    let ids = cx.read(|cx| {
        h.app
            .read(cx)
            .agent
            .as_ref()
            .unwrap()
            .read(cx)
            .mode_choice_ids()
    });
    assert!(
        !ids.iter().any(|id| id == "auto"),
        "Auto hidden on Sonnet 4.5: {ids:?}"
    );
    assert!(ids.iter().any(|id| id == "ask"), "{ids:?}");
    cx.update(|cx| {
        let panel = h.app.read(cx).agent.clone().unwrap();
        panel.update(cx, |panel, cx| {
            panel.set_model_version_for_test("4.6", cx);
        });
    });
    h.wait_for(cx, "sonnet 4.6 auto shown", |cx| {
        cx.read(|cx| {
            h.app.read(cx).agent.as_ref().is_some_and(|a| {
                let a = a.read(cx);
                a.current_model_id().as_deref() == Some("sonnet-4-6")
                    && a.mode_choice_ids().iter().any(|id| id == "auto")
            })
        })
    });
    cx.update(|cx| {
        let panel = h.app.read(cx).agent.clone().unwrap();
        panel.update(cx, |panel, cx| {
            panel.set_model_family_for_test("Haiku", cx);
        });
    });
    h.wait_for(cx, "haiku hides auto", |cx| {
        cx.read(|cx| {
            h.app.read(cx).agent.as_ref().is_some_and(|a| {
                let a = a.read(cx);
                a.current_model_id().as_deref() == Some("haiku-4-5")
                    && !a.mode_choice_ids().iter().any(|id| id == "auto")
            })
        })
    });
}

#[gpui_kit::test]
fn agent_shows_context_usage_after_prompt(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    h.open_folder(h.dir.path(), cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);
    h.ask("hello", cx);
    // Fake agent: 10K + 2 msgs × 5K = 20K of 200K after one turn.
    h.wait_for(cx, "context usage", |cx| {
        cx.read(|cx| {
            h.app
                .read(cx)
                .agent
                .as_ref()
                .is_some_and(|a| a.read(cx).context_usage_label().as_deref() == Some("20K / 200K"))
        })
    });
}

#[gpui_kit::test]
fn agent_chats_belong_to_their_folder_and_survive_switching(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    let a = h.folder("a");
    let b = h.folder("b");

    h.open_folder(&a, cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);
    h.ask("hello", cx);
    assert_eq!(h.transcript(cx), ["you: hello", "agent: echo: hello"]);
    // The first turn starts a silent auto-title job. While it runs, leaving the
    // folder only *defers* the suspend and coming back cancels it — no
    // reconnect, so no `resume` — which is correct but would make this test
    // timing-dependent. Let the job finish first.
    h.wait_for(cx, "auto title lands", |cx| {
        cx.read(|cx| {
            h.app.read(cx).agent.as_ref().is_some_and(|a| {
                a.read(cx).active_chat_title().as_deref() == Some("Generated Title")
            })
        })
    });
    assert_eq!(
        h.saved_chats(&a, cx),
        (vec!["s1".into()], Some("s1".into()))
    );

    // Folder B gets its own, empty chat.
    h.open_folder(&b, cx);
    assert!(!h.agent_visible(cx), "B has its own (hidden) panel state");
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);
    assert!(h.transcript(cx).is_empty());
    assert_eq!(h.saved_chats(&b, cx).0, Vec::<String>::new());

    // Back to A: the parked panel was dropped (idle), so the saved chat is
    // loaded again and its history replays.
    h.open_folder(&a, cx);
    h.wait_ready(cx);
    assert_eq!(h.transcript(cx), ["you: hello", "agent: echo: hello"]);
    h.wait_for(cx, "agent got load", |_| {
        agent.calls().iter().any(|c| c == "load s1")
    });
    assert!(!agent.calls().contains(&"resume s1".to_string()));

    // A fresh app (restart) loads the chat and replays its history.
    let config = cx.read(|cx| h.app.read(cx).config.clone());
    let h2 = Harness::with_config(config, cx);
    h2.open_folder(&a, cx);
    h2.wait_ready(cx);
    assert_eq!(h2.transcript(cx), ["you: hello", "agent: echo: hello"]);
    assert!(agent.calls().contains(&"load s1".to_string()));
}

#[gpui_kit::test]
fn rename_dialog_generate_fills_input_and_saves_only_on_rename(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    let folder = h.folder("proj");
    h.open_folder(&folder, cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);
    h.ask("please fix the flaky test", cx);
    h.wait_for(cx, "auto title lands", |cx| {
        cx.read(|cx| {
            h.app.read(cx).agent.as_ref().is_some_and(|a| {
                a.read(cx).active_chat_title().as_deref() == Some("Generated Title")
            })
        })
    });
    let title = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            h.app
                .read(cx)
                .agent
                .as_ref()
                .unwrap()
                .read(cx)
                .active_chat_title()
        })
    };
    type PanelFn<'a> = &'a dyn Fn(
        &mut crate::agent::AgentPanel,
        &mut gpui_kit::Window,
        &mut gpui_kit::Context<crate::agent::AgentPanel>,
    );
    let panel_update = |cx: &mut TestAppContext, f: PanelFn| {
        h.with_app(cx, |app, window, cx| {
            app.agent
                .clone()
                .unwrap()
                .update(cx, |panel, cx| f(panel, window, cx));
        });
    };
    panel_update(cx, &|panel, _, cx| panel.rename_chat("s1", "Old name", cx));

    panel_update(cx, &|panel, window, cx| {
        panel.confirm_rename_chat("s1".into(), window, cx)
    });
    assert!(h.has("dialog-generate", cx), "Rename dialog is open");
    h.click("dialog-generate", cx);

    // Generating keeps the dialog open and does not rename anything yet.
    assert!(
        h.has("dialog-generate", cx),
        "dialog stays open while generating"
    );
    h.wait_for(cx, "title generated", |cx| {
        cx.read(|cx| {
            h.app
                .read(cx)
                .agent
                .as_ref()
                .unwrap()
                .read(cx)
                .rename_dialog_generating()
                == Some(false)
        })
    });
    assert!(
        h.has("dialog-primary", cx),
        "dialog still open with the result"
    );
    assert_eq!(
        title(cx).as_deref(),
        Some("Old name"),
        "Generate alone never renames"
    );

    h.click("dialog-primary", cx);
    assert!(!h.has("dialog-primary", cx), "Rename closes the dialog");
    assert_eq!(
        title(cx).as_deref(),
        Some("Generated Title"),
        "Rename saves the generated title"
    );
}

#[gpui_kit::test]
fn agent_auto_titles_after_first_turn(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    let folder = h.folder("proj");
    h.open_folder(&folder, cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);
    h.ask("please fix the flaky test", cx);
    h.wait_for(cx, "auto title replaces first-line placeholder", |cx| {
        cx.read(|cx| {
            h.app.read(cx).agent.as_ref().is_some_and(|a| {
                a.read(cx).active_chat_title().as_deref() == Some("Generated Title")
            })
        })
    });
    // Manual rename cancels further auto-title attempts.
    cx.update(|cx| {
        let panel = h.app.read(cx).agent.clone().unwrap();
        panel.update(cx, |panel, cx| {
            panel.rename_chat("s1", "Keep me", cx);
        });
    });
    h.ask("follow up", cx);
    assert_eq!(
        cx.read(|cx| h
            .app
            .read(cx)
            .agent
            .as_ref()
            .unwrap()
            .read(cx)
            .active_chat_title()),
        Some("Keep me".into()),
        "user rename must not be overwritten on later turns"
    );
}

#[gpui_kit::test]
fn agent_rename_and_mode_model_switch(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    let folder = h.folder("proj");
    h.open_folder(&folder, cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);
    h.ask("hello", cx);
    // First turn auto-titles (Claude sends no session_info_update title).
    h.wait_for(cx, "auto chat title", |cx| {
        cx.read(|cx| {
            h.app.read(cx).agent.as_ref().is_some_and(|a| {
                a.read(cx).active_chat_title().as_deref() == Some("Generated Title")
            })
        })
    });

    // Rename is local (persisted with the chat index).
    cx.update(|cx| {
        let panel = h.app.read(cx).agent.clone().unwrap();
        panel.update(cx, |panel, cx| {
            panel.rename_chat("s1", "My notes", cx);
            assert_eq!(panel.active_chat_title().as_deref(), Some("My notes"));
        });
    });
    let titles: Vec<String> = cx.read(|cx| {
        let app = h.app.read(cx);
        let slot = crate::acp::agent_slot_id(&app.config.agent);
        app.config
            .session(&folder.to_string_lossy())
            .map(|s| {
                s.agent_slot(&slot)
                    .chats
                    .into_iter()
                    .map(|c| c.title)
                    .collect()
            })
            .unwrap_or_default()
    });
    assert_eq!(titles, ["My notes"]);

    // Fake agent: Auto, Sonnet 4.5 (+ 4.6 / 1M / Opus), Fast Off.
    assert_eq!(
        cx.read(|cx| h
            .app
            .read(cx)
            .agent
            .as_ref()
            .unwrap()
            .read(cx)
            .current_mode_id()),
        Some("auto".into())
    );
    assert_eq!(
        cx.read(|cx| h
            .app
            .read(cx)
            .agent
            .as_ref()
            .unwrap()
            .read(cx)
            .current_model_id()),
        Some("sonnet-4-5".into())
    );
    assert_eq!(
        cx.read(|cx| {
            h.app
                .read(cx)
                .agent
                .as_ref()
                .unwrap()
                .read(cx)
                .current_model_family()
        }),
        Some("Sonnet".into())
    );
    assert_eq!(
        cx.read(|cx| {
            h.app
                .read(cx)
                .agent
                .as_ref()
                .unwrap()
                .read(cx)
                .current_model_version_label()
        }),
        Some("4.5".into())
    );
    assert_eq!(
        cx.read(|cx| h
            .app
            .read(cx)
            .agent
            .as_ref()
            .unwrap()
            .read(cx)
            .fast_mode_on()),
        Some(false)
    );
    cx.update(|cx| {
        let panel = h.app.read(cx).agent.clone().unwrap();
        panel.update(cx, |panel, cx| {
            panel.set_mode_for_test("code", cx);
            panel.set_model_version_for_test("4.6", cx);
        });
    });
    h.wait_for(cx, "mode/version apply", |_cx| {
        let calls = agent.calls();
        calls.iter().any(|c| c == "set_mode code")
            && calls.iter().any(|c| c == "set_config model=sonnet-4-6")
    });
    assert_eq!(
        cx.read(|cx| h
            .app
            .read(cx)
            .agent
            .as_ref()
            .unwrap()
            .read(cx)
            .current_mode_id()),
        Some("code".into())
    );
    h.wait_for(cx, "sonnet 4.6 selected", |cx| {
        cx.read(|cx| {
            h.app.read(cx).agent.as_ref().is_some_and(|a| {
                let a = a.read(cx);
                a.current_model_id().as_deref() == Some("sonnet-4-6")
                    && a.current_model_version_label().as_deref() == Some("4.6")
                    && a.current_model_context_label().as_deref() == Some("200K")
            })
        })
    });
    cx.update(|cx| {
        let panel = h.app.read(cx).agent.clone().unwrap();
        panel.update(cx, |panel, cx| {
            panel.set_model_context_for_test("1M", cx);
        });
    });
    // A model change drops Fast until the agent's reply restores it, so Fast
    // can only be toggled once the new model's options have arrived.
    h.wait_for(cx, "context 1M + fast option back", |cx| {
        cx.read(|cx| {
            h.app.read(cx).agent.as_ref().is_some_and(|a| {
                let a = a.read(cx);
                a.current_model_id().as_deref() == Some("sonnet-4-6[1m]")
                    && a.fast_mode_on().is_some()
            })
        })
    });
    cx.update(|cx| {
        let panel = h.app.read(cx).agent.clone().unwrap();
        panel.update(cx, |panel, cx| panel.set_fast_mode_for_test(true, cx));
    });
    h.wait_for(cx, "fast on", |_cx| {
        agent.calls().iter().any(|c| c == "set_config fast_mode=on")
    });
    h.wait_for(cx, "1M + fast applied", |cx| {
        cx.read(|cx| {
            h.app.read(cx).agent.as_ref().is_some_and(|a| {
                let a = a.read(cx);
                a.current_model_id().as_deref() == Some("sonnet-4-6[1m]")
                    && a.current_model_context_label().as_deref() == Some("1M")
                    && a.fast_mode_on() == Some(true)
            })
        })
    });
    cx.update(|cx| {
        let panel = h.app.read(cx).agent.clone().unwrap();
        panel.update(cx, |panel, cx| {
            panel.set_model_family_for_test("Opus", cx);
        });
    });
    h.wait_for(cx, "opus family keeps 1M", |cx| {
        cx.read(|cx| {
            h.app.read(cx).agent.as_ref().is_some_and(|a| {
                let a = a.read(cx);
                a.current_model_id().as_deref() == Some("opus-5[1m]")
                    && a.current_model_family().as_deref() == Some("Opus")
                    && a.current_model_context_label().as_deref() == Some("1M")
            })
        })
    });

    // AI title for the open chat (silent turn).
    cx.update(|cx| {
        let panel = h.app.read(cx).agent.clone().unwrap();
        panel.update(cx, |panel, cx| {
            assert!(panel.request_chat_title("s1".into(), cx));
        });
    });
    h.wait_for(cx, "AI chat title", |cx| {
        cx.read(|cx| {
            h.app.read(cx).agent.as_ref().is_some_and(|a| {
                a.read(cx).active_chat_title().as_deref() == Some("Generated Title")
            })
        })
    });

    // Second chat, then Generate for the first via cached transcript.
    let first_id = cx.read(|cx| {
        h.app
            .read(cx)
            .agent
            .as_ref()
            .unwrap()
            .read(cx)
            .active_chat_id()
            .expect("active chat after title")
    });
    h.with_app(cx, |app, window, cx| {
        let panel = app.agent.clone().unwrap();
        panel.update(cx, |panel, cx| {
            panel.new_chat_for_test(window, cx);
        });
    });
    h.wait_ready(cx);
    // Picks are saved per folder (and globally) and re-applied to the new chat.
    h.wait_for(cx, "new chat keeps mode/model/fast", |cx| {
        cx.read(|cx| {
            h.app.read(cx).agent.as_ref().is_some_and(|a| {
                let a = a.read(cx);
                a.current_mode_id().as_deref() == Some("code")
                    && a.current_model_id().as_deref() == Some("opus-5[1m]")
                    && a.fast_mode_on() == Some(true)
            })
        })
    });
    let (saved, global, live) = cx.read(|cx| {
        let app = h.app.read(cx);
        let slot = crate::acp::agent_slot_id(&app.config.agent);
        (
            app.config
                .session(&folder.to_string_lossy())
                .map(|s| s.agent_slot(&slot).prefs),
            app.config.agent_prefs.clone(),
            app.agent.as_ref().unwrap().read(cx).prefs().clone(),
        )
    });
    assert_eq!(live.mode.as_deref(), Some("code"));
    assert_eq!(saved.as_ref(), Some(&live));
    assert_eq!(global, live);
    h.ask("other", cx);
    // The auto-title silent job after that turn must finish before Generate.
    h.wait_for(cx, "auto-title job done", |cx| {
        panel_get(&h, cx, |p, _| p.silent_idle_for_test())
    });
    assert_ne!(
        cx.read(|cx| h
            .app
            .read(cx)
            .agent
            .as_ref()
            .unwrap()
            .read(cx)
            .active_chat_id()),
        Some(first_id.clone())
    );
    cx.update(|cx| {
        let panel = h.app.read(cx).agent.clone().unwrap();
        panel.update(cx, |panel, cx| {
            assert!(
                panel.request_chat_title(first_id.clone(), cx),
                "Generate should work for a non-active chat via cache"
            );
        });
    });
    h.wait_for(cx, "AI title for background chat", |cx| {
        cx.read(|cx| {
            h.app.read(cx).agent.as_ref().is_some_and(|a| {
                a.read(cx).chat_title(&first_id).as_deref() == Some("Generated Title")
            })
        })
    });
}

#[gpui_kit::test]
fn agent_opusplan_switch_hides_model_pickers(cx: &mut TestAppContext) {
    let (h, agent) = opusplan_harness("opusplan", cx);

    assert!(cx.read(|cx| {
        h.app
            .read(cx)
            .agent
            .as_ref()
            .unwrap()
            .read(cx)
            .opusplan_available()
    }));
    assert!(cx.read(|cx| {
        h.app
            .read(cx)
            .agent
            .as_ref()
            .unwrap()
            .read(cx)
            .composer_model_pickers_visible()
    }));
    assert_eq!(
        cx.read(|cx| h
            .app
            .read(cx)
            .agent
            .as_ref()
            .unwrap()
            .read(cx)
            .current_model_id()),
        Some("sonnet-4-5".into())
    );

    // Prefer 1M context first so OpusPlan picks opusplan[1m].
    cx.update(|cx| {
        let panel = h.app.read(cx).agent.clone().unwrap();
        panel.update(cx, |panel, cx| {
            panel.set_model_version_for_test("4.6", cx);
            panel.set_model_context_for_test("1M", cx);
        });
    });
    h.wait_for(cx, "sonnet 1M before opusplan", |cx| {
        cx.read(|cx| {
            h.app
                .read(cx)
                .agent
                .as_ref()
                .is_some_and(|a| a.read(cx).current_model_id().as_deref() == Some("sonnet-4-6[1m]"))
        })
    });

    cx.update(|cx| {
        let panel = h.app.read(cx).agent.clone().unwrap();
        panel.update(cx, |panel, cx| {
            panel.set_opusplan_for_test(true, cx);
        });
    });
    h.wait_for(cx, "opusplan[1m] set", |_cx| {
        agent
            .calls()
            .iter()
            .any(|c| c == "set_config model=opusplan[1m]")
    });
    h.wait_for(cx, "opusplan on + pickers hidden", |cx| {
        cx.read(|cx| {
            h.app.read(cx).agent.as_ref().is_some_and(|a| {
                let a = a.read(cx);
                a.opusplan_on()
                    && a.current_model_id().as_deref() == Some("opusplan[1m]")
                    && !a.composer_model_pickers_visible()
            })
        })
    });
    // OpusPlan is Switch-only — never a Model family row.
    assert!(
        !cx.read(|cx| {
            h.app
                .read(cx)
                .agent
                .as_ref()
                .unwrap()
                .read(cx)
                .model_picker_families_for_test()
                .iter()
                .any(|f| f.to_ascii_lowercase().contains("opus plan"))
        }),
        "Opus Plan must not appear in the Model picker"
    );

    // Claude resolves the alias to a concrete id when Mode changes — Switch
    // stays on from prefs, pickers stay hidden, and we re-pin `opusplan`.
    let calls_before_mode = agent.calls().len();
    cx.update(|cx| {
        let panel = h.app.read(cx).agent.clone().unwrap();
        panel.update(cx, |panel, cx| {
            panel.simulate_resolved_model_for_test("sonnet-4-6", cx);
            panel.set_mode_for_test("code", cx);
        });
    });
    h.wait_for(cx, "mode code after opusplan", |cx| {
        cx.read(|cx| {
            h.app
                .read(cx)
                .agent
                .as_ref()
                .is_some_and(|a| a.read(cx).current_mode_id().as_deref() == Some("code"))
        })
    });
    h.wait_for(cx, "reassert opusplan after mode", |_cx| {
        agent.calls()[calls_before_mode..]
            .iter()
            .any(|c| c == "set_config model=opusplan[1m]")
    });
    assert!(
        cx.read(|cx| {
            h.app.read(cx).agent.as_ref().is_some_and(|a| {
                let a = a.read(cx);
                a.opusplan_on()
                    && a.current_model_id().as_deref() == Some("opusplan[1m]")
                    && !a.composer_model_pickers_visible()
            })
        }),
        "OpusPlan must stay on and re-pin the alias when Mode changes"
    );

    cx.update(|cx| {
        let panel = h.app.read(cx).agent.clone().unwrap();
        panel.update(cx, |panel, cx| {
            panel.set_opusplan_for_test(false, cx);
        });
    });
    h.wait_for(cx, "restore prior model", |_cx| {
        agent
            .calls()
            .iter()
            .any(|c| c == "set_config model=sonnet-4-6[1m]")
    });
    h.wait_for(cx, "opusplan off + pickers back", |cx| {
        cx.read(|cx| {
            h.app.read(cx).agent.as_ref().is_some_and(|a| {
                let a = a.read(cx);
                !a.opusplan_on()
                    && a.current_model_id().as_deref() == Some("sonnet-4-6[1m]")
                    && a.composer_model_pickers_visible()
            })
        })
    });

    // OpusPlan off + Mode→Plan must re-pin the concrete model (overrides a
    // Claude settings.json `opusplan` default — Switch stays off).
    let calls_before_plan = agent.calls().len();
    cx.update(|cx| {
        let panel = h.app.read(cx).agent.clone().unwrap();
        panel.update(cx, |panel, cx| {
            panel.set_mode_for_test("plan", cx);
        });
    });
    h.wait_for(cx, "mode plan with opusplan off", |cx| {
        cx.read(|cx| {
            h.app
                .read(cx)
                .agent
                .as_ref()
                .is_some_and(|a| a.read(cx).current_mode_id().as_deref() == Some("plan"))
        })
    });
    h.wait_for(cx, "re-pin concrete model", |_cx| {
        agent.calls()[calls_before_plan..]
            .iter()
            .any(|c| c == "set_config model=sonnet-4-6[1m]")
    });
    assert!(
        cx.read(|cx| {
            h.app.read(cx).agent.as_ref().is_some_and(|a| {
                let a = a.read(cx);
                !a.opusplan_on()
                    && a.current_model_id().as_deref() == Some("sonnet-4-6[1m]")
                    && a.composer_model_pickers_visible()
            })
        }),
        "OpusPlan off must stay off after Mode→Plan and keep Sonnet"
    );
}

fn panel_do(
    h: &Harness,
    cx: &mut TestAppContext,
    f: impl FnOnce(&mut crate::agent::AgentPanel, &mut gpui_kit::Context<crate::agent::AgentPanel>),
) {
    cx.update(|cx| {
        let panel = h.app.read(cx).agent.clone().unwrap();
        panel.update(cx, f);
    });
}

fn panel_get<R>(
    h: &Harness,
    cx: &mut TestAppContext,
    f: impl FnOnce(&crate::agent::AgentPanel, &gpui_kit::App) -> R,
) -> R {
    cx.read(|cx| f(h.app.read(cx).agent.as_ref().unwrap().read(cx), cx))
}

/// Open a ready **Claude** agent panel (FakeAgent). OpusPlan is Claude-only;
/// default [`Harness::new`] uses a placeholder custom command so tests do not
/// spawn a real Claude — remember the Claude slot + clear `agent.command`.
fn opusplan_harness(name: &str, cx: &mut TestAppContext) -> (Harness, FakeAgent) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    // Default config: `agent.command` is None (Claude). Do not use
    // [`Harness::new`]'s placeholder custom binary.
    let h = Harness::with_config(AppConfig::default(), cx);
    let folder = h.folder(name);
    remember_workspace_agent(&h, &folder, "claude", cx);
    h.open_folder(&folder, cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);
    (h, agent)
}

/// Like [`opusplan_harness`], but the agent already runs `opusplan` when the
/// chat opens (the flag setting or a terminal `"model":"opusplan"`) and the
/// saved prefs are `prefs`.
fn opusplan_running_harness(
    name: &str,
    prefs: crate::config::AgentPrefs,
    cx: &mut TestAppContext,
) -> (Harness, FakeAgent) {
    let agent = FakeAgent::new();
    agent.set_model_id("opusplan");
    crate::acp::testing::install(&agent);
    let h = Harness::with_config(
        AppConfig {
            agent_prefs: prefs,
            ..AppConfig::default()
        },
        cx,
    );
    let folder = h.folder(name);
    remember_workspace_agent(&h, &folder, "claude", cx);
    h.open_folder(&folder, cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);
    (h, agent)
}

fn remember_workspace_agent(h: &Harness, folder: &Path, slot: &str, cx: &mut TestAppContext) {
    let key = folder.to_string_lossy().into_owned();
    let slot = slot.to_owned();
    cx.update(|cx| {
        h.app.update(cx, |app, _| {
            app.config.put_session(
                key,
                crate::config::WorkspaceSession {
                    agent: Some(slot),
                    ..Default::default()
                },
            );
        });
    });
}

#[gpui_kit::test]
fn agent_opusplan_switch_starts_off_even_when_the_agent_runs_the_alias(cx: &mut TestAppContext) {
    let (h, agent) = opusplan_running_harness(
        "opusplan-default-off",
        crate::config::AgentPrefs::default(),
        cx,
    );
    assert!(
        panel_get(&h, cx, |p, _| p.opusplan_available()),
        "Switch is offered"
    );
    h.wait_for(cx, "alias replaced by a concrete model", |_| {
        agent
            .calls()
            .iter()
            .any(|c| c.starts_with("set_config model=") && !c.contains("opusplan"))
    });
    assert!(
        !panel_get(&h, cx, |p, _| p.opusplan_on()),
        "Switch starts off"
    );
    assert!(panel_get(&h, cx, |p, _| p.composer_model_pickers_visible()));
}

#[gpui_kit::test]
fn agent_opusplan_switch_stays_on_when_the_user_turned_it_on(cx: &mut TestAppContext) {
    use crate::config::{AgentPrefValue, AgentPrefs};
    let mut prefs = AgentPrefs::default();
    prefs
        .config
        .insert("model".into(), AgentPrefValue::Value("opusplan".into()));
    let (h, agent) = opusplan_running_harness("opusplan-stays-on", prefs, cx);
    h.wait_for(cx, "alias pinned", |_| {
        agent
            .calls()
            .iter()
            .any(|c| c == "set_config model=opusplan")
    });
    assert!(panel_get(&h, cx, |p, _| p.opusplan_on()));
}

fn calls_since(agent: &FakeAgent, from: usize) -> Vec<String> {
    agent.calls()[from..].to_vec()
}

#[gpui_kit::test]
fn agent_opusplan_mode_picker_path_repins_alias(cx: &mut TestAppContext) {
    let (h, agent) = opusplan_harness("opusplan-picker", cx);

    // Plain (non-1M) alias, remembered previous model.
    panel_do(&h, cx, |p, cx| p.set_opusplan_for_test(true, cx));
    h.wait_for(cx, "opusplan set", |_| {
        agent
            .calls()
            .iter()
            .any(|c| c == "set_config model=opusplan")
    });
    assert_eq!(
        panel_get(&h, cx, |p, _| p.model_before_opusplan_for_test()),
        Some("sonnet-4-5".into())
    );

    // The Mode picker uses `set_config_value`, not legacy `set_mode`.
    let before = agent.calls().len();
    panel_do(&h, cx, |p, cx| p.set_config_for_test("mode", "plan", cx));
    h.wait_for(cx, "mode + alias re-pinned", |_| {
        let c = calls_since(&agent, before);
        c.iter().any(|c| c == "set_config mode=plan")
            && c.iter().any(|c| c == "set_config model=opusplan")
    });
    assert_eq!(
        panel_get(&h, cx, |p, _| p.mode_config_current_for_test()),
        Some("plan".into())
    );
    assert!(panel_get(&h, cx, |p, _| p.opusplan_on()));
    assert!(!panel_get(&h, cx, |p, _| p.composer_model_pickers_visible()));

    // Off restores the model used before turning it on.
    panel_do(&h, cx, |p, cx| p.set_opusplan_for_test(false, cx));
    h.wait_for(cx, "previous model restored", |_| {
        agent
            .calls()
            .iter()
            .any(|c| c == "set_config model=sonnet-4-5")
    });
    assert_eq!(
        panel_get(&h, cx, |p, _| p.model_before_opusplan_for_test()),
        None
    );
    assert!(!panel_get(&h, cx, |p, _| p.opusplan_on()));
}

#[gpui_kit::test]
fn agent_opusplan_remembers_previous_model_across_restart(cx: &mut TestAppContext) {
    use crate::config::{AgentPrefValue, AgentPrefs};

    let (h, agent) = opusplan_harness("opusplan-restart", cx);

    // Turning on persists the previous model with the other prefs.
    panel_do(&h, cx, |p, cx| p.set_opusplan_for_test(true, cx));
    h.wait_for(cx, "opusplan on", |cx| {
        panel_get(&h, cx, |p, _| p.opusplan_on())
    });
    let saved = cx.read(|cx| h.app.read(cx).config.agent_prefs.clone());
    assert_eq!(saved.model_before_opusplan.as_deref(), Some("sonnet-4-5"));

    // A restart leaves only the saved prefs: alias on, previous = Opus 5.
    let mut prefs = AgentPrefs::default();
    prefs
        .config
        .insert("model".into(), AgentPrefValue::Value("opusplan".into()));
    prefs.model_before_opusplan = Some("opus-5".into());
    panel_do(&h, cx, |p, _| p.seed_prefs_for_test(prefs));
    let before = agent.calls().len();
    panel_do(&h, cx, |p, cx| p.set_opusplan_for_test(false, cx));
    h.wait_for(cx, "saved previous model restored", |_| {
        calls_since(&agent, before)
            .iter()
            .any(|c| c == "set_config model=opus-5")
    });
    assert_eq!(
        panel_get(&h, cx, |p, _| p.model_before_opusplan_for_test()),
        None
    );
    let saved = cx.read(|cx| h.app.read(cx).config.agent_prefs.clone());
    assert_eq!(saved.model_before_opusplan, None);
}

#[gpui_kit::test]
fn agent_opusplan_off_ignores_previous_model_agent_no_longer_offers(cx: &mut TestAppContext) {
    use crate::config::{AgentPrefValue, AgentPrefs};

    let (h, agent) = opusplan_harness("opusplan-stale", cx);
    let mut prefs = AgentPrefs::default();
    prefs
        .config
        .insert("model".into(), AgentPrefValue::Value("opusplan".into()));
    prefs.model_before_opusplan = Some("retired-model".into());
    panel_do(&h, cx, |p, _| p.seed_prefs_for_test(prefs));
    let before = agent.calls().len();
    panel_do(&h, cx, |p, cx| p.set_opusplan_for_test(false, cx));
    // Falls back to the live model — never the retired id, never list order.
    h.wait_for(cx, "live model kept", |_| {
        calls_since(&agent, before)
            .iter()
            .any(|c| c == "set_config model=sonnet-4-5")
    });
    assert!(
        !agent.calls().iter().any(|c| c.contains("retired-model")),
        "must not send a model the agent does not advertise"
    );
}

#[gpui_kit::test]
fn agent_opusplan_agent_mode_update_repins_but_config_update_does_not(cx: &mut TestAppContext) {
    use agent_client_protocol::schema::v1::{ConfigOptionUpdate, CurrentModeUpdate, SessionUpdate};

    let (h, agent) = opusplan_harness("opusplan-updates", cx);
    panel_do(&h, cx, |p, cx| p.set_opusplan_for_test(true, cx));
    h.wait_for(cx, "opusplan on", |cx| {
        panel_get(&h, cx, |p, _| p.opusplan_on())
    });

    // Claude changes Mode by itself (e.g. leaves Plan) — re-pin the alias.
    let before = agent.calls().len();
    panel_do(&h, cx, |p, cx| {
        p.apply_update_for_test(
            SessionUpdate::CurrentModeUpdate(CurrentModeUpdate::new("plan")),
            cx,
        );
    });
    h.wait_for(cx, "alias re-pinned after agent mode change", |_| {
        calls_since(&agent, before)
            .iter()
            .any(|c| c == "set_config model=opusplan")
    });

    // A config update reporting the resolved model must NOT trigger set_config
    // (that would fight Claude's own resolution in a loop).
    let options = panel_get(&h, cx, |p, _| p.config_options_for_test());
    panel_do(&h, cx, |p, cx| {
        p.simulate_resolved_model_for_test("sonnet-4-6", cx);
        p.apply_update_for_test(
            SessionUpdate::ConfigOptionUpdate(ConfigOptionUpdate::new(options)),
            cx,
        );
    });
    let after = agent.calls().len();
    cx.run_until_parked();
    assert_eq!(
        calls_since(&agent, after)
            .iter()
            .filter(|c| c.starts_with("set_config"))
            .count(),
        0,
        "ConfigOptionUpdate must not re-assert the model"
    );
    assert!(
        panel_get(&h, cx, |p, _| p.opusplan_on()),
        "Switch stays on from prefs"
    );
}

#[gpui_kit::test]
fn agent_opusplan_switch_click_toggles_and_locks_during_turn(cx: &mut TestAppContext) {
    let (h, agent) = opusplan_harness("opusplan-click", cx);
    assert!(
        h.has("agent-opusplan", cx),
        "Switch mounted when advertised"
    );

    // Locked while a chat turn runs (start it first: clicking the Switch
    // moves focus off the composer).
    assert!(!panel_get(&h, cx, |p, _| p.config_controls_locked_for_test()));
    let release = agent.arm_hold();
    h.input("hold", cx);
    h.press("enter", cx);
    h.wait_for(cx, "turn running", |cx| {
        panel_get(&h, cx, |p, _| p.is_turn_running())
    });
    assert!(panel_get(&h, cx, |p, _| p.config_controls_locked_for_test()));
    let before = agent.calls().len();
    h.click("agent-opusplan", cx);
    assert!(
        !calls_since(&agent, before)
            .iter()
            .any(|c| c.starts_with("set_config")),
        "disabled Switch must not change the model mid-turn"
    );
    agent.release_hold(release);
    h.wait_ready(cx);

    h.click("agent-opusplan", cx);
    h.wait_for(cx, "switch on via click", |cx| {
        panel_get(&h, cx, |p, _| {
            p.opusplan_on() && !p.composer_model_pickers_visible()
        })
    });
    h.click("agent-opusplan", cx);
    h.wait_for(cx, "switch off via click", |cx| {
        panel_get(&h, cx, |p, _| {
            !p.opusplan_on() && p.composer_model_pickers_visible()
        })
    });
}

#[gpui_kit::test]
fn agent_opusplan_switch_hidden_when_agent_lacks_alias(cx: &mut TestAppContext) {
    let (h, _agent) = opusplan_harness("opusplan-absent", cx);
    // Drop the alias from the advertised Model choices.
    panel_do(&h, cx, |p, cx| {
        use agent_client_protocol::schema::v1::{
            ConfigOptionUpdate, SessionConfigKind, SessionConfigSelectOptions, SessionUpdate,
        };
        let mut options = p.config_options_for_test();
        for opt in &mut options {
            if opt.id.0.as_ref() == "model"
                && let SessionConfigKind::Select(select) = &mut opt.kind
                && let SessionConfigSelectOptions::Ungrouped(list) = &mut select.options
            {
                list.retain(|o| !o.value.0.starts_with("opusplan"));
            }
        }
        p.apply_update_for_test(
            SessionUpdate::ConfigOptionUpdate(ConfigOptionUpdate::new(options)),
            cx,
        );
    });
    assert!(!panel_get(&h, cx, |p, _| p.opusplan_available()));
    assert!(!h.has("agent-opusplan", cx), "no alias → no Switch");
    assert!(panel_get(&h, cx, |p, _| p.composer_model_pickers_visible()));
}

#[gpui_kit::test]
fn custom_agent_config_shows_model_fast_context_effort(cx: &mut TestAppContext) {
    // An agent that advertises Model + Fast + Context + Effort as separate
    // configOptions gets the same composer chrome Claude uses.
    use agent_client_protocol::schema::v1::{
        ConfigOptionUpdate, SessionConfigOption, SessionConfigOptionCategory,
        SessionConfigSelectOption, SessionUpdate,
    };

    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::with_config(AppConfig::default(), cx);
    let folder = h.folder("custom-params");
    remember_workspace_agent(&h, &folder, "gemini", cx);
    h.open_folder(&folder, cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);

    panel_do(&h, cx, |p, cx| {
        let options = vec![
            SessionConfigOption::select(
                "mode",
                "Mode",
                "agent",
                vec![
                    SessionConfigSelectOption::new("ask", "Ask"),
                    SessionConfigSelectOption::new("agent", "Agent"),
                ],
            )
            .category(SessionConfigOptionCategory::Mode),
            SessionConfigOption::select(
                "model",
                "Model",
                "grok-4.7",
                // Nine+ choices → composer menu uses the fixed 240px scroll
                // viewport (shorter catalogs stay natural height).
                vec![
                    SessionConfigSelectOption::new("grok-4.7", "Grok 4.7"),
                    SessionConfigSelectOption::new("claude-4.5-sonnet", "Claude 4.5 Sonnet"),
                    SessionConfigSelectOption::new("claude-4.6-opus", "Claude 4.6 Opus"),
                    SessionConfigSelectOption::new("gpt-5.4", "GPT-5.4"),
                    SessionConfigSelectOption::new("composer-2", "Composer 2"),
                    SessionConfigSelectOption::new("gemini-3", "Gemini 3"),
                    SessionConfigSelectOption::new("kimi-k2.5", "Kimi K2.5"),
                    SessionConfigSelectOption::new("auto", "Auto"),
                    SessionConfigSelectOption::new("deepseek", "DeepSeek"),
                ],
            )
            .category(SessionConfigOptionCategory::Model),
            SessionConfigOption::select(
                "fast",
                "Fast",
                "true",
                vec![
                    SessionConfigSelectOption::new("true", "On"),
                    SessionConfigSelectOption::new("false", "Off"),
                ],
            )
            .category(SessionConfigOptionCategory::ModelConfig),
            SessionConfigOption::select(
                "context",
                "Context",
                "256k",
                vec![
                    SessionConfigSelectOption::new("256k", "256K"),
                    SessionConfigSelectOption::new("1m", "1M"),
                ],
            )
            .category(SessionConfigOptionCategory::ModelConfig),
            SessionConfigOption::select(
                "effort",
                "Effort",
                "high",
                vec![
                    SessionConfigSelectOption::new("low", "Low"),
                    SessionConfigSelectOption::new("high", "High"),
                ],
            )
            .category(SessionConfigOptionCategory::ThoughtLevel),
            // A long agent list (Claude ships many) must not push Fast off-screen.
            SessionConfigOption::select(
                "agent",
                "Agent",
                "default",
                (0..24)
                    .map(|n| SessionConfigSelectOption::new(format!("a{n}"), format!("Agent {n}")))
                    .chain([SessionConfigSelectOption::new("default", "Default")])
                    .collect::<Vec<_>>(),
            ),
        ];
        p.apply_update_for_test(
            SessionUpdate::ConfigOptionUpdate(ConfigOptionUpdate::new(options)),
            cx,
        );
    });
    cx.run_until_parked();

    assert!(
        h.has("agent-model-button", cx) || h.has("agent-model-family-button", cx),
        "Model picker (flat or family)"
    );
    let model_trigger = if h.has("agent-model-button", cx) {
        "agent-model-button"
    } else {
        "agent-model-family-button"
    };
    h.click(model_trigger, cx);
    cx.run_until_parked();
    let list_id = if model_trigger == "agent-model-button" {
        "agent-model-list"
    } else {
        "agent-model-family-list"
    };
    let item0 = if model_trigger == "agent-model-button" {
        "agent-model-item-0"
    } else {
        "agent-model-family-item-0"
    };
    assert!(
        h.has(list_id, cx) || h.has(item0, cx),
        "Model menu opens (scroll list or first item)"
    );
    h.click(model_trigger, cx);
    assert!(h.has("agent-context-button", cx), "Context picker");
    assert!(!h.has("agent-opusplan", cx), "OpusPlan stays Claude-only");

    // Fast + Effort live in one options dropdown, not on the row.
    assert!(!h.has("agent-fast-mode", cx), "Fast is packed away");
    h.click("agent-options-button", cx);
    assert!(h.has("agent-fast-mode", cx), "Fast Switch in the dropdown");
    let fast = cx
        .update_window(h.window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.try_find("agent-fast-mode").expect("fast switch")
        })
        .unwrap();
    let viewport = cx
        .update_window(h.window.into(), |_, window, _| window.viewport_size())
        .unwrap();
    assert!(
        fast.visible()
            && fast.bounds().top() >= px(0.)
            && fast.bounds().bottom() <= viewport.height,
        "Fast Switch on screen with a long agent list: {:?}",
        fast.bounds()
    );
    h.click("agent-config-effort-item-0", cx);
    let effort = h.with_app(cx, |app, _, cx| {
        let options = app
            .agent
            .as_ref()
            .unwrap()
            .read(cx)
            .config_options_for_test();
        options.into_iter().find(|o| o.id.0.as_ref() == "effort")
    });
    let effort = match effort.map(|o| o.kind) {
        Some(agent_client_protocol::schema::v1::SessionConfigKind::Select(s)) => {
            s.current_value.to_string()
        }
        _ => String::new(),
    };
    assert_eq!(effort, "low", "Effort pick applies");
    assert!(
        h.has("agent-fast-mode", cx),
        "dropdown stays open after a pick"
    );
    h.click("agent-options-button", cx);

    // Utility settings mirror Context + Fast.
    h.click("agent-settings-button", cx);
    assert!(
        h.has("agent-settings-utility-context-button", cx),
        "Utility Context picker"
    );
}

#[gpui_kit::test]
fn custom_agent_hides_opusplan_and_keeps_model_pickers(cx: &mut TestAppContext) {
    // Sticky Claude `opusplan` prefs (or a FakeAgent list that still advertises
    // the alias) must not hide a custom agent's composer Model row / show OpusPlan.
    use crate::config::{AgentPrefValue, AgentPrefs};

    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let mut prefs = AgentPrefs::default();
    prefs
        .config
        .insert("model".into(), AgentPrefValue::Value("opusplan".into()));
    let h = Harness::with_config(
        AppConfig {
            agent_prefs: prefs,
            ..AppConfig::default()
        },
        cx,
    );
    let folder = h.folder("custom-no-opusplan");
    remember_workspace_agent(&h, &folder, "gemini", cx);
    h.open_folder(&folder, cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);

    assert!(
        !panel_get(&h, cx, |p, _| p.opusplan_available()),
        "OpusPlan is Claude-only"
    );
    assert!(!panel_get(&h, cx, |p, _| p.opusplan_on()));
    assert!(
        !h.has("agent-opusplan", cx),
        "custom agent composer must not show OpusPlan Switch"
    );
    assert!(
        panel_get(&h, cx, |p, _| p.composer_model_pickers_visible()),
        "custom agent keeps Model pickers (like Utility)"
    );
    assert!(
        !agent
            .calls()
            .iter()
            .any(|c| c.starts_with("set_config model=") && c.contains("opusplan")),
        "must not pin Claude opusplan onto a custom agent"
    );
}

#[gpui_kit::test]
fn quitting_while_the_agent_runs_asks_first(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    let folder = h.folder("q");
    h.open_folder(&folder, cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);

    let release = agent.arm_hold();
    h.input("hold", cx);
    h.press("enter", cx);
    h.wait_for(cx, "turn running", |cx| {
        cx.read(|cx| {
            h.app
                .read(cx)
                .agent
                .as_ref()
                .is_some_and(|a| a.read(cx).is_turn_running())
        })
    });
    h.with_app(cx, |app, window, cx| {
        assert!(!app.confirm_quit(window, cx), "must ask, not quit");
    });
    assert!(h.has("dialog-secondary", cx), "Quit Anyway offered");
    assert!(h.has("dialog-primary", cx), "Keep Working offered");
    h.click("dialog-primary", cx);
    assert!(!h.has("dialog-secondary", cx));
    agent.release_hold(release);
}

#[gpui_kit::test]
fn agent_running_multiline_command_keeps_the_status_line_one_row(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    h.open_folder(h.dir.path(), cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);
    let release = agent.arm_hold();
    h.input("long", cx);
    h.press("enter", cx);
    let app = h.app.clone();
    h.wait_for(cx, "command running", move |cx| {
        cx.read(|cx| {
            app.read(cx).agent.as_ref().is_some_and(|a| {
                a.read(cx)
                    .activity_label_for_test()
                    .is_some_and(|l| l.contains("line 59"))
            })
        })
    });
    let height = cx
        .update_window(h.window.into(), |_, window, cx| {
            window.render_frame(cx);
            window
                .try_find("agent-chat-busy")
                .map(|e| e.bounds().size.height)
        })
        .unwrap()
        .expect("status line while the turn runs");
    agent.release_hold(release);
    h.wait_ready(cx);
    assert!(height < gpui_kit::px(48.), "one row, got {height:?}");
}

#[gpui_kit::test]
fn agent_queues_follow_up_while_a_turn_runs(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    let folder = h.folder("q");
    h.open_folder(&folder, cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);

    let release = agent.arm_hold();
    h.input("hold", cx);
    h.press("enter", cx);
    h.wait_for(cx, "first turn running", |cx| {
        cx.read(|cx| {
            h.app
                .read(cx)
                .agent
                .as_ref()
                .is_some_and(|a| a.read(cx).is_turn_running())
        })
    });
    h.input("next", cx);
    h.press("enter", cx);
    assert_eq!(
        cx.read(|cx| h
            .app
            .read(cx)
            .agent
            .as_ref()
            .unwrap()
            .read(cx)
            .outbound_queue_len()),
        1,
        "follow-up should be queued while hold runs"
    );
    assert_eq!(
        cx.read(|cx| h
            .app
            .read(cx)
            .agent
            .as_ref()
            .unwrap()
            .read(cx)
            .outbound_previews()),
        ["next"]
    );
    let t = h.transcript(cx);
    assert!(t.iter().any(|l| l == "you: hold"), "{t:?}");
    assert!(
        !t.iter().any(|l| l == "you: next"),
        "queued bubble waits until drain: {t:?}"
    );

    // Queue a second follow-up, then drop the first from the strip.
    h.input("skip-me", cx);
    h.press("enter", cx);
    assert_eq!(
        cx.read(|cx| h
            .app
            .read(cx)
            .agent
            .as_ref()
            .unwrap()
            .read(cx)
            .outbound_previews()),
        ["next", "skip-me"]
    );
    cx.update(|cx| {
        let panel = h.app.read(cx).agent.clone().unwrap();
        panel.update(cx, |panel, cx| panel.remove_outbound_for_test(1, cx));
    });
    assert_eq!(
        cx.read(|cx| h
            .app
            .read(cx)
            .agent
            .as_ref()
            .unwrap()
            .read(cx)
            .outbound_previews()),
        ["next"]
    );

    agent.release_hold(release);
    // Wall-clock: the fake agent blocks a real thread on hold; GPUI's test
    // clock does not advance that.
    for _ in 0..200 {
        cx.run_until_parked();
        let lines = h.transcript(cx);
        if lines.iter().any(|l| l == "agent: echo: next") {
            assert_eq!(
                lines,
                [
                    "you: hold",
                    "agent: echo: hold",
                    "you: next",
                    "agent: echo: next",
                ],
                "{lines:?}"
            );
            assert_eq!(
                cx.read(|cx| h
                    .app
                    .read(cx)
                    .agent
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .outbound_queue_len()),
                0
            );
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(10));
    }
    panic!(
        "queued follow-up never drained; transcript={:?} queue={}",
        h.transcript(cx),
        cx.read(|cx| h
            .app
            .read(cx)
            .agent
            .as_ref()
            .unwrap()
            .read(cx)
            .outbound_queue_len()),
    );
}

/// Improve, Git Suggest and titles run on throwaway sessions, so a running user
/// turn must neither block them nor have its own stream swallowed by them.
#[gpui_kit::test]
fn silent_jobs_run_while_a_user_turn_runs(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    let folder = h.folder("beside");
    h.open_folder(&folder, cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);
    h.ask("first question", cx);
    h.wait_for(cx, "auto title lands", |cx| {
        cx.read(|cx| {
            h.app.read(cx).agent.as_ref().is_some_and(|a| {
                a.read(cx).active_chat_title().as_deref() == Some("Generated Title")
            })
        })
    });
    let panel_read = |cx: &mut TestAppContext, f: &dyn Fn(&crate::agent::AgentPanel) -> bool| {
        cx.read(|cx| f(h.app.read(cx).agent.as_ref().unwrap().read(cx)))
    };

    // A user turn is now running (held open).
    let release = agent.arm_hold();
    h.input("hold", cx);
    h.press("enter", cx);
    h.wait_for(cx, "turn running", |cx| {
        panel_read(cx, &|p| p.is_turn_running())
    });
    assert!(
        panel_read(cx, &|p| p.can_suggest_commit()),
        "Git Suggest allowed during a turn"
    );
    assert!(
        panel_read(cx, &|p| p.can_silent_prompt()),
        "silent jobs allowed during a turn"
    );

    // Improve beside the turn: the draft is rewritten, the turn keeps running.
    h.agent_composer("fix the flaky overlay", cx);
    assert!(
        cx.update(|cx| {
            let panel = h.app.read(cx).agent.clone().unwrap();
            panel.update(cx, |panel, cx| panel.request_improve_for_test(cx))
        }),
        "Improve starts while a turn runs"
    );
    h.wait_for(cx, "improve finished", |cx| {
        panel_read(cx, &|p| !p.is_improving_for_test())
    });
    assert!(
        panel_read(cx, &|p| p.is_turn_running()),
        "Improve leaves the user turn running"
    );

    // A title for the open chat beside the turn.
    cx.update(|cx| {
        let panel = h.app.read(cx).agent.clone().unwrap();
        panel.update(cx, |panel, cx| {
            panel.rename_chat("s1", "Old name", cx);
            assert!(
                panel.request_chat_title("s1".into(), cx),
                "title starts while a turn runs"
            );
        });
    });
    h.wait_for(cx, "title beside the turn", |cx| {
        cx.read(|cx| {
            h.app.read(cx).agent.as_ref().is_some_and(|a| {
                a.read(cx).active_chat_title().as_deref() == Some("Generated Title")
            })
        })
    });
    assert!(
        panel_read(cx, &|p| p.is_turn_running()),
        "title leaves the user turn running"
    );

    // The turn's own reply is intact: nothing was swallowed by the silent jobs.
    agent.release_hold(release);
    h.wait_for(cx, "held turn finishes", |cx| {
        h.transcript(cx).iter().any(|l| l == "agent: echo: hold")
    });
    let lines = h.transcript(cx);
    assert_eq!(
        lines,
        [
            "you: first question",
            "agent: echo: first question",
            "you: hold",
            "agent: echo: hold"
        ],
        "{lines:?}"
    );
}

#[gpui_kit::test]
fn agent_improve_cancel_does_not_show_chat_stop(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    let folder = h.folder("improv");
    h.open_folder(&folder, cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);

    let release = agent.arm_hold();
    h.agent_composer("fix the flaky overlay", cx);
    cx.update(|cx| {
        let panel = h.app.read(cx).agent.clone().unwrap();
        panel.update(cx, |panel, cx| {
            assert!(
                panel.request_improve_for_test(cx),
                "Improve should start on a ready draft"
            );
        });
    });
    h.wait_for(cx, "improve in flight", |cx| {
        cx.read(|cx| {
            h.app
                .read(cx)
                .agent
                .as_ref()
                .is_some_and(|a| a.read(cx).is_improving_for_test())
        })
    });
    assert!(
        !h.has("agent-stop", cx),
        "Improve must not mount the chat Stop control"
    );
    assert!(
        h.has("agent-improve", cx),
        "Improve control stays mounted as cancel ×"
    );
    assert!(
        !cx.read(|cx| h
            .app
            .read(cx)
            .agent
            .as_ref()
            .unwrap()
            .read(cx)
            .is_turn_running()),
        "Improve is silent — open chat must stay idle"
    );

    // The throwaway session must exist agent-side before cancel can target it.
    h.wait_for(cx, "improve prompt reached the agent", |_| {
        agent.calls().iter().any(|c| c == "improve s2")
    });
    h.click("agent-improve", cx);
    h.wait_for(cx, "improve cancelled", |cx| {
        cx.read(|cx| {
            h.app
                .read(cx)
                .agent
                .as_ref()
                .is_some_and(|a| !a.read(cx).is_improving_for_test())
        })
    });
    assert!(
        !h.has("agent-stop", cx),
        "cancelling Improve must not leave Stop visible"
    );
    assert!(
        !cx.read(|cx| h
            .app
            .read(cx)
            .agent
            .as_ref()
            .unwrap()
            .read(cx)
            .is_turn_running()),
        "Improve cancel must not touch the open chat turn"
    );
    // Wire level: only the throwaway Improve session is cancelled — never the
    // open chat's session (the old `cancel()` hit both).
    let home = cx
        .read(|cx| {
            h.app
                .read(cx)
                .agent
                .as_ref()
                .unwrap()
                .read(cx)
                .active_chat_id()
        })
        .expect("open chat");
    // The fake agent is single-threaded and blocked on the hold, so it only
    // reads the cancel notification once released; the late reply must then be
    // dropped by the panel.
    agent.release_hold(release);
    h.wait_for(cx, "cancel reaches the agent", |_| {
        agent.calls().iter().any(|c| c.starts_with("cancel "))
    });
    assert!(
        !agent.calls().iter().any(|c| c == &format!("cancel {home}")),
        "Improve cancel must not cancel the open chat session"
    );
    cx.run_until_parked();
    assert_eq!(
        cx.read(|cx| {
            h.app
                .read(cx)
                .agent
                .as_ref()
                .unwrap()
                .read(cx)
                .composer_text_for_test(cx)
        }),
        "fix the flaky overlay",
        "cancelled Improve must leave the draft untouched"
    );
}

#[gpui_kit::test]
fn switching_away_mid_turn_lets_it_finish_then_stops_the_agent(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    let a = h.folder("a");
    let b = h.folder("b");
    h.open_folder(&a, cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);
    let panel_a = cx.read(|cx| h.app.read(cx).agent.clone().unwrap());

    // "shout" makes the fake agent read a file first: the turn is still
    // running when we leave. (The read fails — `/w` does not exist — and the
    // agent ends the turn with that error, in the background.)
    h.input("shout", cx);
    h.press("enter", cx);
    h.open_folder(&b, cx);
    let suspended = panel_a.clone();
    h.wait_for(cx, "background turn to end", move |cx| {
        cx.read(|cx| suspended.read(cx).is_suspended())
    });
    let transcript = cx.read(|cx| panel_a.read(cx).transcript(cx));
    assert_eq!(transcript.first().map(String::as_str), Some("you: shout"));
}

#[gpui_kit::test]
fn agent_answers_pending_permission(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    let folder = h.folder("proj");
    h.open_folder(&folder, cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);

    let reply = cx.update(|cx| {
        let panel = h.app.read(cx).agent.clone().unwrap();
        panel.update(cx, |panel, cx| panel.inject_pending_permission_for_test(cx))
    });
    assert!(cx.read(|cx| {
        h.app
            .read(cx)
            .agent
            .as_ref()
            .unwrap()
            .read(cx)
            .has_pending_permission_for_test()
    }));
    assert!(
        h.has("agent-perm-t-perm-allow", cx),
        "Allow permission button is in the tree"
    );

    cx.update(|cx| {
        let panel = h.app.read(cx).agent.clone().unwrap();
        panel.update(cx, |panel, cx| {
            panel.answer_permission_for_test("allow", cx);
        });
    });
    assert!(!cx.read(|cx| {
        h.app
            .read(cx)
            .agent
            .as_ref()
            .unwrap()
            .read(cx)
            .has_pending_permission_for_test()
    }));
    let answered = reply.try_recv().expect("permission reply");
    assert_eq!(
        answered.map(|id| id.to_string()),
        Some("allow".into()),
        "panel forwarded Allow to the ACP reply channel"
    );
}

#[gpui_kit::test]
fn agent_deletes_chat(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    let folder = h.folder("proj");
    h.open_folder(&folder, cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);
    h.ask("hello", cx);
    assert_eq!(h.saved_chats(&folder, cx).0, vec!["s1".to_string()]);

    h.with_app(cx, |app, window, cx| {
        let panel = app.agent.clone().expect("agent");
        panel.update(cx, |panel, cx| {
            panel.delete_chat_for_test("s1", window, cx);
        });
    });

    let ids = h.saved_chats(&folder, cx).0;
    assert!(
        !ids.contains(&"s1".to_string()),
        "s1 removed from index: {ids:?}"
    );
    // The agent runs on its own thread — wait for the request to land.
    h.wait_for(cx, "agent got delete", |_| {
        agent.calls().iter().any(|c| c == "delete s1")
    });
    let calls = agent.calls();
    assert!(
        calls.iter().any(|c| c == "delete s1"),
        "fake agent got delete: {calls:?}"
    );
}

#[gpui_kit::test]
fn legacy_cursor_agent_session_opens_claude(cx: &mut TestAppContext) {
    // A session saved by a build that still had Cursor Agent must open Claude
    // (no picker, no `cursor-agent` spawn).
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::with_config(AppConfig::default(), cx);
    let folder = h.folder("proj");
    remember_workspace_agent(&h, &folder, "cursor-agent", cx);
    h.open_folder(&folder, cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);

    assert_eq!(
        panel_get(&h, cx, |p, _| crate::acp::agent_slot_id(p.settings())),
        "claude"
    );
    assert!(!h.has("agent-pick-claude", cx), "no agent picker anymore");
    assert!(!h.has("agent-switch-button", cx), "no agent switch anymore");
}

#[gpui_kit::test]
fn agent_install_and_login_screens(cx: &mut TestAppContext) {
    // No FakeAgent: we only assert empty-state chrome, never npm / auth.
    let h = Harness::new(cx);
    let folder = h.folder("proj");
    h.open_folder(&folder, cx);
    h.press("secondary-shift-b", cx);

    cx.update(|cx| {
        let panel = h.app.read(cx).agent.clone().unwrap();
        panel.update(cx, |panel, cx| panel.force_not_installed_for_test(cx));
    });
    assert!(h.has("agent-install", cx), "Install button");

    cx.update(|cx| {
        let panel = h.app.read(cx).agent.clone().unwrap();
        panel.update(cx, |panel, cx| panel.force_login_required_for_test(cx));
    });
    assert!(h.has("agent-retry", cx), "Retry after login");
    assert!(h.has("agent-login-0", cx), "login method button");
}

#[gpui_kit::test]
fn tree_create_file_and_folder_land_on_disk(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let root = h.dir.path().to_path_buf();
    h.open_folder(&root, cx);

    let file = root.join("fresh.txt");
    let r = h.with_app(cx, |app, w, cx| {
        app.create_file_in(&root, "fresh.txt", w, cx)
    });
    assert!(r.is_ok(), "{r:?}");
    assert!(file.is_file());
    assert!(h.tab(&file, cx).is_some(), "new file opens as a tab");

    let dir = root.join("nested");
    let r = h.with_app(cx, |app, w, cx| {
        app.create_folder_in(&root, "nested", w, cx)
    });
    assert!(r.is_ok(), "{r:?}");
    assert!(dir.is_dir());

    let r = h.with_app(cx, |app, w, cx| {
        app.create_file_in(&root, "fresh.txt", w, cx)
    });
    assert!(r.is_err(), "duplicate name refused");
}

#[gpui_kit::test]
fn tree_rename_remaps_open_tab(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let path = h.file("old.txt", "body\n");
    h.open_folder(h.dir.path(), cx);
    h.open(&path, cx);
    assert_eq!(h.tab(&path, cx).map(|(_, t)| t), Some("body\n".into()));

    let renamed = h.dir.path().join("new.txt");
    let r = h.with_app(cx, |app, w, cx| app.rename_path(&path, "new.txt", w, cx));
    assert!(r.is_ok(), "{r:?}");
    assert!(!path.exists() && renamed.exists());
    assert!(h.tab(&renamed, cx).is_some());
    assert!(h.tab(&path, cx).is_none());
    assert_eq!(
        h.tab(&renamed, cx).map(|(_, t)| t),
        Some("body\n".into()),
        "buffer text follows the rename"
    );
}

fn java_tree_fixture(root: &std::path::Path) -> std::path::PathBuf {
    let src = root.join("src/main/java/com/acme");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(
        root.join("pom.xml"),
        "<project>\n    <groupId>com.acme</groupId>\n    <artifactId>shop</artifactId>\n    <version>1.0</version>\n</project>\n",
    )
    .unwrap();
    src
}

#[gpui_kit::test]
fn java_new_type_through_the_inline_name_row(cx: &mut TestAppContext) {
    use crate::java_project::JavaKind;
    let h = Harness::new(cx);
    let root = h.dir.path().to_path_buf();
    let pkg = java_tree_fixture(&root);
    h.open_folder(&root, cx);

    h.with_app(cx, |app, w, cx| {
        app.on_new_java_in(
            &crate::ui::file_tree::NewJavaIn {
                dir: pkg.clone(),
                kind: JavaKind::Record,
            },
            w,
            cx,
        );
        let edit = app.tree_edit.as_ref().expect("inline name row opens");
        edit.input
            .update(cx, |input, cx| input.set_value("Point", w, cx));
        app.commit_tree_edit(w, cx);
    });
    let file = pkg.join("Point.java");
    let text = std::fs::read_to_string(&file).expect("file created");
    assert!(text.starts_with("package com.acme;"), "{text}");
    assert!(text.contains("public record Point()"), "{text}");
    assert!(h.tab(&file, cx).is_some(), "new type opens as a tab");
    h.with_app(cx, |app, _, _| assert!(app.tree_edit.is_none()));

    // A bad name keeps the row open and creates nothing.
    h.with_app(cx, |app, w, cx| {
        app.on_new_java_in(
            &crate::ui::file_tree::NewJavaIn {
                dir: pkg.clone(),
                kind: JavaKind::Class,
            },
            w,
            cx,
        );
        let edit = app.tree_edit.as_ref().unwrap();
        edit.input
            .update(cx, |input, cx| input.set_value("class", w, cx));
        app.commit_tree_edit(w, cx);
        assert!(app.tree_edit.is_some(), "invalid name keeps the edit open");
    });
    assert!(!pkg.join("class.java").exists());
}

#[gpui_kit::test]
fn java_new_package_and_module(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let root = h.dir.path().to_path_buf();
    let pkg = java_tree_fixture(&root);
    h.open_folder(&root, cx);

    let r = h.with_app(cx, |app, _, cx| {
        app.create_java_package_in(&pkg, "core.util", cx)
    });
    assert!(r.is_ok(), "{r:?}");
    assert!(pkg.join("core/util").is_dir());

    let r = h.with_app(cx, |app, w, cx| {
        app.create_java_module_in(&root, "orders", false, w, cx)
    });
    assert!(r.is_ok(), "{r:?}");
    assert!(root.join("orders/pom.xml").is_file());
    assert!(root.join("orders/src/main/java").is_dir());
    let pom = std::fs::read_to_string(root.join("pom.xml")).unwrap();
    assert!(pom.contains("<module>orders</module>"), "{pom}");

    let r = h.with_app(cx, |app, w, cx| {
        app.create_java_module_in(&pkg, "nope", false, w, cx)
    });
    assert!(r.is_err(), "no build file there");
}

#[gpui_kit::test]
fn java_tree_move_and_rename_fix_the_sources(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let root = h.dir.path().to_path_buf();
    let pkg = java_tree_fixture(&root);
    let src = root.join("src/main/java");
    std::fs::write(
        pkg.join("Util.java"),
        "package com.acme;\n\npublic class Util {}\n",
    )
    .unwrap();
    std::fs::create_dir_all(src.join("com/other")).unwrap();
    let user = src.join("com/other/User.java");
    std::fs::write(
        &user,
        "package com.other;\n\nimport com.acme.Util;\n\nclass User {\n    Util u;\n}\n",
    )
    .unwrap();
    h.open_folder(&root, cx);

    // Move Util.java into com/other, then rename it.
    let r = h.with_app(cx, |app, w, cx| {
        app.move_path(&pkg.join("Util.java"), &src.join("com/other"), w, cx)
    });
    assert!(r.is_ok(), "{r:?}");
    cx.run_until_parked();
    let moved = src.join("com/other/Util.java");
    assert!(
        std::fs::read_to_string(&moved)
            .unwrap()
            .starts_with("package com.other;")
    );
    assert!(
        std::fs::read_to_string(&user)
            .unwrap()
            .contains("import com.other.Util;")
    );

    let r = h.with_app(cx, |app, w, cx| app.rename_path(&moved, "Tool.java", w, cx));
    assert!(r.is_ok(), "{r:?}");
    cx.run_until_parked();
    let user_text = std::fs::read_to_string(&user).unwrap();
    assert!(user_text.contains("Tool u;"), "{user_text}");
    assert!(
        std::fs::read_to_string(src.join("com/other/Tool.java"))
            .unwrap()
            .contains("public class Tool")
    );
}

/// What the real folder / file context menus offer, built by the same
/// functions the tree's right-click uses.
fn tree_menu_labels(h: &Harness, path: &Path, cx: &mut TestAppContext) -> Vec<String> {
    let path = path.to_path_buf();
    h.with_app(cx, |_, window, cx| {
        let menu = gpui_kit::component::menu::PopupMenu::build(window, cx, move |m, window, cx| {
            if path.is_dir() {
                crate::ui::file_tree::new_menu(m, &path, window, cx)
            } else {
                crate::ui::file_tree::java_file_items(m, &path)
            }
        });
        menu.read(cx).item_labels(cx)
    })
}

#[gpui_kit::test]
fn java_tree_menus_offer_the_right_items(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let root = h.dir.path().to_path_buf();
    let pkg = java_tree_fixture(&root);
    std::fs::create_dir_all(root.join("src/test/java/com/acme")).unwrap();
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::fs::write(
        pkg.join("App.java"),
        "package com.acme;\n\npublic class App {\n    public static void main(String[] a) {}\n}\n",
    )
    .unwrap();
    std::fs::write(
        pkg.join("Plain.java"),
        "package com.acme;\n\nclass Plain {}\n",
    )
    .unwrap();
    h.open_folder(&root, cx);

    let has = |labels: &[String], l: &str| labels.iter().any(|x| x == l);

    // A package folder in main sources.
    let labels = tree_menu_labels(&h, &pkg, cx);
    for want in [
        "New/File",
        "New/Folder",
        "New/Java Class",
        "New/Interface",
        "New/Enum",
        "New/Record",
        "New/Annotation",
        "New/Abstract Class",
        "New/Exception",
        "New/Package",
    ] {
        assert!(has(&labels, want), "{want} missing in {labels:?}");
    }
    assert!(!has(&labels, "New/JUnit Test"), "tests only in test roots");
    assert!(!has(&labels, "New/Spring Service"), "no Spring here");

    // A test package gets JUnit Test.
    let labels = tree_menu_labels(&h, &root.join("src/test/java/com/acme"), cx);
    assert!(has(&labels, "New/JUnit Test"), "{labels:?}");

    // The module folder offers modules, not Java types.
    let labels = tree_menu_labels(&h, &root, cx);
    assert!(has(&labels, "New/Maven Module…"), "{labels:?}");
    assert!(!has(&labels, "New/Java Class"), "{labels:?}");
    assert!(
        !has(&labels, "New/Spring Boot Module…"),
        "not a Spring Boot parent"
    );

    // A plain folder keeps the flat New File / New Folder.
    let labels = tree_menu_labels(&h, &root.join("docs"), cx);
    assert_eq!(labels, ["New File", "New Folder"]);

    // Java files.
    let labels = tree_menu_labels(&h, &pkg.join("App.java"), cx);
    assert_eq!(
        labels,
        ["Run", "Copy Qualified Name", "Copy Path from Source Root"]
    );
    let labels = tree_menu_labels(&h, &pkg.join("Plain.java"), cx);
    assert!(!has(&labels, "Run"), "{labels:?}");
    let labels = tree_menu_labels(&h, &root.join("pom.xml"), cx);
    assert!(has(&labels, "Reload Project"), "{labels:?}");

    // Spring Boot appears once the build mentions it.
    std::fs::write(
        root.join("pom.xml"),
        "<project><artifactId>shop</artifactId><parent><artifactId>spring-boot-starter-parent</artifactId></parent></project>",
    )
    .unwrap();
    let labels = tree_menu_labels(&h, &pkg, cx);
    for want in [
        "New/Spring REST Controller",
        "New/Spring Service",
        "New/JPA Entity",
    ] {
        assert!(has(&labels, want), "{want} missing in {labels:?}");
    }
    let labels = tree_menu_labels(&h, &root, cx);
    assert!(has(&labels, "New/Spring Boot Module…"), "{labels:?}");
}

#[gpui_kit::test]
fn java_tree_rows_use_role_icons_and_copy_names(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let root = h.dir.path().to_path_buf();
    let pkg = java_tree_fixture(&root);
    std::fs::write(pkg.join("App.java"), "package com.acme;\n\nclass App {}\n").unwrap();
    h.open_folder(&root, cx);
    let r = |p: &Path| crate::java_project::dir_role(p);
    use crate::java_project::DirRole::*;
    assert_eq!(r(&root), Some(Module));
    assert_eq!(r(&root.join("src/main/java")), Some(Source));
    assert_eq!(r(&pkg), Some(Package));
    // Copy actions write the system clipboard.
    h.with_app(cx, |app, w, cx| {
        app.on_copy_qualified_name(
            &crate::ui::file_tree::CopyQualifiedName(pkg.join("App.java")),
            w,
            cx,
        );
    });
    let copied = cx.read(|cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(copied.as_deref(), Some("com.acme.App"));
    h.with_app(cx, |app, w, cx| {
        app.on_copy_source_path(
            &crate::ui::file_tree::CopySourcePath(pkg.join("App.java")),
            w,
            cx,
        );
    });
    let copied = cx.read(|cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(copied.as_deref(), Some("com/acme/App.java"));
}

impl Harness {
    fn terminal_visible(&self, cx: &mut TestAppContext) -> bool {
        cx.read(|cx| self.app.read(cx).terminal.read(cx).is_visible())
    }

    fn terminal_session_count(&self, cx: &mut TestAppContext) -> usize {
        cx.read(|cx| self.app.read(cx).terminal.read(cx).session_cwds().len())
    }
}

#[gpui_kit::test]
fn terminal_toggle_spawns_session_and_hides(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.open_folder(h.dir.path(), cx);
    assert!(!h.terminal_visible(cx));
    assert_eq!(h.terminal_session_count(cx), 0);

    // Call the same handlers the keybinding / menu use (test window focus
    // often misses `ctrl-\`` chords).
    h.with_app(cx, |app, w, cx| {
        app.on_toggle_terminal(&crate::app::ToggleTerminal, w, cx);
    });
    assert!(h.terminal_visible(cx), "toggle opens the panel");
    assert_eq!(
        h.terminal_session_count(cx),
        1,
        "first toggle creates a shell"
    );

    h.with_app(cx, |app, w, cx| {
        app.on_toggle_terminal(&crate::app::ToggleTerminal, w, cx);
    });
    assert!(
        !h.terminal_visible(cx),
        "toggle hides without dropping the session"
    );
    assert_eq!(h.terminal_session_count(cx), 1);

    h.with_app(cx, |app, w, cx| {
        app.on_toggle_terminal(&crate::app::ToggleTerminal, w, cx);
    });
    assert!(h.terminal_visible(cx), "show again reuses the session");
    assert_eq!(h.terminal_session_count(cx), 1);
}

#[gpui_kit::test]
fn terminal_new_adds_another_tab(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.open_folder(h.dir.path(), cx);
    h.with_app(cx, |app, w, cx| {
        app.on_toggle_terminal(&crate::app::ToggleTerminal, w, cx);
    });
    assert_eq!(h.terminal_session_count(cx), 1);

    h.with_app(cx, |app, w, cx| {
        app.on_new_terminal(&crate::app::NewTerminal, w, cx);
    });
    assert!(h.terminal_visible(cx));
    assert_eq!(h.terminal_session_count(cx), 2, "New Terminal adds a tab");
}

#[gpui_kit::test]
fn save_as_writes_new_path_and_leaves_original(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.open_folder(h.dir.path(), cx);
    let path = h.file("a.txt", "hello");
    h.open(&path, cx);
    h.input("X", cx);
    assert_eq!(h.tab(&path, cx), Some((true, "Xhello".into())));

    let as_path = h.dir.path().join("a-copy.txt");
    let r = h.with_app(cx, |app, w, cx| {
        app.save_as_to(&path, as_path.clone(), w, cx)
    });
    assert!(r.is_ok(), "{r:?}");

    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "hello",
        "original untouched"
    );
    assert_eq!(std::fs::read_to_string(&as_path).unwrap(), "Xhello");
    assert!(h.tab(&path, cx).is_none(), "tab left the old path");
    assert_eq!(h.tab(&as_path, cx), Some((false, "Xhello".into())));
}

#[gpui_kit::test]
fn dirty_buffer_text_restores_with_the_folder_session(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let a = h.folder("a");
    let b = h.folder("b");
    let path = a.join("note.txt");
    std::fs::write(&path, "base").unwrap();

    h.open_folder(&a, cx);
    h.open(&path, cx);
    h.input("EDIT-", cx);
    assert_eq!(h.tab(&path, cx), Some((true, "EDIT-base".into())));

    // Switch away: Don't Save still persist_session (with unsaved_text) first.
    h.open_folder(&b, cx);
    assert!(
        h.has("dialog-secondary", cx),
        "unsaved-changes before switch"
    );
    h.click("dialog-secondary", cx);
    assert!(h.tab(&path, cx).is_none());

    h.open_folder(&a, cx);
    assert_eq!(
        h.tab(&path, cx),
        Some((true, "EDIT-base".into())),
        "unsaved text + dirty mark come back with the folder"
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "base",
        "disk unchanged"
    );
}

#[gpui_kit::test]
fn quit_asks_to_save_untitled_multi_root_workspace(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let first = h.folder("first");
    let second = h.folder("second");
    h.open_folder(&first, cx);
    h.with_app(cx, |app, window, cx| {
        app.add_folders(std::slice::from_ref(&second), window, cx);
        assert!(
            app.workspace.is_untitled_multi_root(),
            "two roots, no workspace file"
        );
        assert!(
            !app.confirm_quit(window, cx),
            "must show a dialog, not quit immediately"
        );
    });
    assert!(
        h.has("dialog-secondary", cx),
        "Save workspace? dialog (Don't Save / Save…)"
    );
    // Cancel — don't drive quit in the harness.
    h.click("dialog-cancel", cx);
    assert!(!h.has("dialog-secondary", cx));
}

#[gpui_kit::test]
fn disk_reload_keeps_selection(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let path = h.file("a.txt", "abcdefghij");
    h.open(&path, cx);
    h.with_app(cx, |app, _, cx| {
        let state = app
            .tabs
            .iter()
            .find(|t| t.path == path)
            .and_then(|t| t.editor_state())
            .expect("editor")
            .clone();
        state.update(cx, |state, cx| state.set_selected_range(3..7, cx));
    });

    std::fs::write(&path, "abcdefghijXXX").unwrap();
    h.with_app(cx, |app, window, cx| {
        app.reload_open_file_from_disk(&path, window, cx);
    });

    let (text, range) = h.with_app(cx, |app, _, cx| {
        let tab = app.tabs.iter().find(|t| t.path == path).expect("tab");
        let state = tab.editor_state().expect("editor");
        let range = state.read(cx).selected_range();
        (
            tab.editor_state().unwrap().read(cx).value().to_string(),
            range,
        )
    });
    assert_eq!(text, "abcdefghijXXX");
    assert_eq!(range, 3..7, "selection survives clean reload");
}

#[gpui_kit::test]
fn deleted_clean_tab_closes_dirty_stays(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let clean = h.file("clean.txt", "ok");
    let dirty = h.file("dirty.txt", "ok");
    h.open(&clean, cx);
    h.open(&dirty, cx);
    h.input("X", cx);
    assert_eq!(h.tab(&dirty, cx).map(|t| t.0), Some(true));

    std::fs::remove_file(&clean).unwrap();
    std::fs::remove_file(&dirty).unwrap();
    h.with_app(cx, |app, window, cx| {
        use crate::watch::FsChange;
        app.apply_fs_changes(
            vec![
                FsChange {
                    path: clean.clone(),
                    structural: true,
                },
                FsChange {
                    path: dirty.clone(),
                    structural: true,
                },
            ],
            window,
            cx,
        );
    });

    assert!(h.tab(&clean, cx).is_none(), "clean deleted tab closes");
    assert_eq!(
        h.tab(&dirty, cx),
        Some((true, "Xok".into())),
        "dirty deleted tab keeps buffer"
    );
}

#[gpui_kit::test]
fn reconcile_reloads_clean_tab_after_external_write(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let path = h.file("a.txt", "old");
    h.open(&path, cx);
    std::fs::write(&path, "new").unwrap();
    h.with_app(cx, |app, window, cx| {
        app.reconcile_open_tabs_with_disk(window, cx);
    });
    assert_eq!(h.tab(&path, cx), Some((false, "new".into())));
}

#[gpui_kit::test]
fn workspace_settings_overlay_font_tab_and_format(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let root = h.folder("proj");
    let ws = h
        .dir
        .path()
        .join(format!("proj.{}", crate::workspace::WORKSPACE_EXTENSION));
    std::fs::write(
        &ws,
        r#"{
  "folders": [{ "path": "proj" }],
  "settings": {
    "editor.fontSize": 20,
    "tabSize": 4,
    "editor.formatOnSave": false
  }
}"#,
    )
    .unwrap();
    // Folder path in the file is relative to the workspace file's directory.
    assert_eq!(root, h.dir.path().join("proj"));

    h.with_app(cx, |app, window, cx| {
        app.open_workspace_file(&ws, window, cx);
        let eff = app.effective_config();
        assert_eq!(eff.font_size, 20.0);
        assert_eq!(eff.tab_size, 4);
        assert!(!eff.lsp.format_on_save);
        assert_eq!(
            app.config.font_size,
            AppConfig::default().font_size,
            "user config untouched"
        );
    });
}

#[gpui_kit::test]
fn tab_indent_is_detected_per_file_else_config(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let four = h.file("four.py", "def f():\n    if x:\n        y\n");
    let tabs = h.file("tabs.go", "func f() {\n\tif x {\n\t\ty\n\t}\n}\n");
    let flat = h.file("flat.txt", "a\nb\n");
    for p in [&four, &tabs, &flat] {
        h.open(p, cx);
    }
    h.with_app(cx, |app, _, _| {
        let indent = |p: &Path| {
            app.tabs
                .iter()
                .find(|t| t.path == p)
                .unwrap()
                .indent()
                .unwrap()
        };
        assert_eq!(
            (indent(&four).tab_size, indent(&four).hard_tabs),
            (4, false)
        );
        assert!(indent(&tabs).hard_tabs);
        assert_eq!(
            (indent(&flat).tab_size, indent(&flat).hard_tabs),
            (2, false)
        );
    });
}

#[gpui_kit::test]
fn save_formats_supported_files_with_bun_fmt(cx: &mut TestAppContext) {
    if crate::runtime::bun_path().is_none() {
        return;
    }
    let h = Harness::new(cx);
    let path = h.file("a.ts", "function f(){\n      return 1\n}\n");
    h.open(&path, cx);
    h.press("secondary-s", cx);
    let formatted = "function f() {\n  return 1;\n}\n";
    assert_eq!(std::fs::read_to_string(&path).unwrap(), formatted);
    assert_eq!(h.tab(&path, cx), Some((false, formatted.into())));
}

#[gpui_kit::test]
fn bun_setup_dialog_cannot_be_dismissed(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.with_app(cx, |app, window, cx| app.show_bun_setup(window, cx));
    assert!(h.has("bun-install", cx), "setup dialog is open");
    assert!(h.has("bun-quit", cx));
    h.press("escape", cx);
    assert!(h.has("bun-install", cx), "Esc must not close it");
}

fn fake_jdk(h: &Harness, name: &str, version: &str) -> PathBuf {
    let bin = if cfg!(windows) {
        ("java.exe", "javac.exe")
    } else {
        ("java", "javac")
    };
    h.file(&format!("{name}/bin/{}", bin.0), "");
    h.file(&format!("{name}/bin/{}", bin.1), "");
    h.file(
        &format!("{name}/release"),
        &format!("JAVA_VERSION=\"{version}\"\nIMPLEMENTOR=\"Test\"\n"),
    );
    h.dir.path().join(name)
}

#[gpui_kit::test]
fn jdk_picker_shows_for_maven_project_and_choice_persists(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let plain = h.folder("plain");
    h.open_folder(&plain, cx);
    assert!(
        !h.has("status-jdk", cx),
        "no JDK item outside Java projects"
    );

    let proj = h.folder("proj");
    std::fs::write(proj.join("pom.xml"), "<project/>").unwrap();
    h.open_folder(&proj, cx);
    assert!(h.has("status-jdk", cx), "pom.xml opens the JDK item");

    let jdk17 = fake_jdk(&h, "jdk17", "17.0.9");
    let jdk21 = fake_jdk(&h, "jdk21", "21.0.2");
    h.with_app(cx, |app, window, cx| {
        app.register_jdk(&jdk17, window, cx);
        app.register_jdk(&jdk21, window, cx);
        app.select_jdk(jdk17.canonicalize().unwrap(), window, cx);
    });
    let (label, saved) = cx.read(|cx| {
        let app = h.app.read(cx);
        let key = app.workspace.session_key().unwrap();
        (
            app.active_jdk().map(|j| j.short_label()),
            app.config.session(&key).and_then(|s| s.java_home.clone()),
        )
    });
    assert_eq!(label.as_deref(), Some("JDK 17"));
    assert_eq!(saved, Some(jdk17.canonicalize().unwrap()));

    h.click("status-jdk", cx);
    assert!(h.has("jdk-pick-0", cx), "picker lists detected JDKs");
    assert!(h.has("jdk-add", cx));
    assert!(h.has("jdk-rescan", cx));
}

#[gpui_kit::test]
fn java_file_with_only_old_jdk_warns_that_jdtls_needs_21(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let proj = h.folder("proj");
    h.open_folder(&proj, cx);
    let jdk17 = fake_jdk(&h, "jdk17", "17.0.9");
    h.with_app(cx, |app, window, cx| app.register_jdk(&jdk17, window, cx));
    let main = h.file("proj/Main.java", "class Main {}\n");
    h.open(&main, cx);
    assert!(cx.read(|cx| h.app.read(cx).jdtls_old_jdk_warned));
}

#[gpui_kit::test]
fn java_run_menu_lists_maven_tasks_only_for_build_projects(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let plain = h.folder("plain");
    h.open_folder(&plain, cx);
    assert!(!h.has("sidebar-java", cx));

    let proj = h.folder("proj");
    std::fs::write(proj.join("pom.xml"), "<project/>").unwrap();
    h.open_folder(&proj, cx);
    assert!(h.has("sidebar-java", cx));
    h.click("sidebar-java", cx);
    assert!(h.has("java-task-0-0", cx), "first Maven task is listed");
    assert!(h.has("java-task-0-4", cx), "clean install is listed");
}

#[cfg(unix)]
#[gpui_kit::test]
fn running_a_task_uses_the_wrapper_and_project_jdk(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt;
    let h = Harness::new(cx);
    let proj = h.folder("proj");
    std::fs::write(proj.join("pom.xml"), "<project/>").unwrap();
    let wrapper = proj.join("mvnw");
    std::fs::write(&wrapper, "#!/bin/sh\necho \"$JAVA_HOME|$*\" > ran.txt\n").unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    h.open_folder(&proj, cx);
    let jdk17 = fake_jdk(&h, "jdk17", "17.0.9");
    h.with_app(cx, |app, window, cx| {
        app.register_jdk(&jdk17, window, cx);
        app.run_java_task(0, 4, window, cx); // clean install
    });
    let out = proj.join("ran.txt");
    for _ in 0..100 {
        if out.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let text = std::fs::read_to_string(&out).expect("task ran");
    assert_eq!(
        text.trim(),
        format!("{}|clean install", jdk17.canonicalize().unwrap().display())
    );
}

/// Maven project in `name` whose `mvnw` runs `body`.
#[cfg(unix)]
fn maven_project(h: &Harness, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let proj = h.folder(name);
    std::fs::write(proj.join("pom.xml"), "<project/>").unwrap();
    let wrapper = proj.join("mvnw");
    std::fs::write(&wrapper, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    proj
}

#[cfg(unix)]
fn wait_for(path: &Path) -> String {
    for _ in 0..200 {
        if let Ok(text) = std::fs::read_to_string(path)
            && !text.is_empty()
        {
            return text;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    panic!("{} never appeared", path.display());
}

#[cfg(unix)]
#[gpui_kit::test]
fn run_configurations_save_run_and_delete(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let proj = maven_project(&h, "proj", "echo \"$*\" > ran.txt");
    h.open_folder(&proj, cx);
    let jdk = fake_jdk(&h, "jdk21", "21.0.2");
    h.with_app(cx, |app, window, cx| {
        app.register_jdk(&jdk, window, cx);
        app.save_run_config(
            "dev".into(),
            proj.clone(),
            "spring-boot:run -Dspring-boot.run.profiles=dev".into(),
            cx,
        );
    });
    let saved = cx.read(|cx| {
        let app = h.app.read(cx);
        let key = app.workspace.session_key().unwrap();
        app.config.session(&key).map(|s| s.java_runs.len())
    });
    assert_eq!(saved, Some(1), "stored in the workspace session");

    h.click("sidebar-java", cx);
    assert!(h.has("java-config-0", cx), "configuration is listed");
    h.click("java-config-0", cx);
    assert_eq!(
        wait_for(&proj.join("ran.txt")).trim(),
        "spring-boot:run -Dspring-boot.run.profiles=dev"
    );

    h.with_app(cx, |app, _, cx| app.remove_run_config(0, cx));
    assert!(cx.read(|cx| h.app.read(cx).java_runs.is_empty()));
}

#[cfg(unix)]
#[gpui_kit::test]
fn stop_interrupts_a_running_task(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let proj = maven_project(
        &h,
        "proj",
        "trap 'echo stopped > stopped.txt; exit 0' INT\necho started > started.txt\nwhile true; do sleep 0.1; done",
    );
    h.open_folder(&proj, cx);
    let jdk = fake_jdk(&h, "jdk21", "21.0.2");
    h.with_app(cx, |app, window, cx| {
        app.register_jdk(&jdk, window, cx);
        app.run_java_task(0, 0, window, cx);
    });
    wait_for(&proj.join("started.txt"));
    h.with_app(cx, |app, window, cx| app.stop_java_tasks(window, cx));
    assert_eq!(wait_for(&proj.join("stopped.txt")).trim(), "stopped");
}

/// A task that ends with an error plays the failure sound; one the user
/// stops (even though its handler exits non-zero) does not.
#[cfg(unix)]
#[gpui_kit::test]
fn a_task_that_exits_non_zero_plays_the_failure_sound(cx: &mut TestAppContext) {
    let failing = |h: &Harness, name: &str, body: &str, cx: &mut TestAppContext| {
        let proj = maven_project(h, name, body);
        h.open_folder(&proj, cx);
        let jdk = fake_jdk(h, &format!("jdk-{name}"), "21.0.2");
        h.with_app(cx, |app, window, cx| {
            app.register_jdk(&jdk, window, cx);
            app.run_java_task(0, 0, window, cx);
        });
        proj
    };
    let h = Harness::new(cx);
    let before = crate::notify::failure_sounds_for_test();
    failing(&h, "fails", "echo ran > ran.txt\nexit 3", cx);
    h.wait_for(cx, "failure sound after exit 3", |_| {
        crate::notify::failure_sounds_for_test() == before + 1
    });

    let proj = failing(
        &h,
        "stopped",
        "trap 'echo stopped > stopped.txt; exit 3' INT\necho started > started.txt\nwhile true; do sleep 0.1; done",
        cx,
    );
    wait_for(&proj.join("started.txt"));
    h.with_app(cx, |app, window, cx| app.stop_java_tasks(window, cx));
    wait_for(&proj.join("stopped.txt"));
    h.wait_for(cx, "stopped task gone", |cx| {
        running_tasks(&h, cx).is_empty()
    });
    assert_eq!(
        crate::notify::failure_sounds_for_test(),
        before + 1,
        "a task the user stopped is not a failure"
    );

    // Terminal settings off: a failing task stays silent too.
    h.with_app(cx, |app, _, cx| {
        app.terminal.update(cx, |t, _| t.set_failure_sound(false))
    });
    let proj = failing(&h, "muted", "echo ran > ran.txt\nexit 3", cx);
    h.wait_for(cx, "muted task ran", |_| proj.join("ran.txt").exists());
    let ticks = std::cell::Cell::new(0);
    h.wait_for(cx, "task exit seen", |_| {
        ticks.set(ticks.get() + 1);
        ticks.get() > 100
    });
    assert_eq!(crate::notify::failure_sounds_for_test(), before + 1);
}

/// A failing command typed into a shell tab plays the failure sound through
/// the real PTY, the shell hooks and the view's reader.
#[cfg(all(unix, not(target_os = "macos")))]
#[gpui_kit::test]
fn a_failed_shell_command_plays_the_failure_sound(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.open_folder(h.dir.path(), cx);
    let hermetic_home = empty_home(&h);
    h.with_app(cx, |app, w, cx| {
        app.terminal.update(cx, |t, _| {
            t.set_shell(Some("bash".into()));
            t.set_shell_env(hermetic_home);
        });
        app.on_toggle_terminal(&crate::app::ToggleTerminal, w, cx);
    });
    let before = crate::notify::failure_sounds_for_test();
    let type_line = |line: &'static str, cx: &mut TestAppContext| {
        h.with_app(cx, |app, _, cx| {
            app.terminal
                .update(cx, |t, cx| t.run_line_for_test(line, cx))
        });
    };
    // Wait for the first prompt so the hooks are loaded before we type.
    std::thread::sleep(std::time::Duration::from_millis(500));
    type_line("true", cx);
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert_eq!(crate::notify::failure_sounds_for_test(), before);
    type_line("false", cx);
    h.wait_for(cx, "failure sound after `false`", |_| {
        crate::notify::failure_sounds_for_test() == before + 1
    });
}

/// Environment for a shell tab that must not read the developer's own rc files.
#[cfg(all(unix, not(target_os = "macos")))]
fn empty_home(h: &Harness) -> Vec<(String, String)> {
    let home = h.folder("shell-home");
    std::fs::write(home.join(".bashrc"), "PS1='$ '\n").unwrap();
    vec![("HOME".into(), home.to_string_lossy().into_owned())]
}

/// Terminal settings: the sound switch is in the dialog, on by default, and
/// turning it off silences shell tabs at once (and is remembered).
#[cfg(all(unix, not(target_os = "macos")))]
#[gpui_kit::test]
fn terminal_failure_sound_can_be_turned_off(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.open_folder(h.dir.path(), cx);
    let hermetic_home = empty_home(&h);
    h.with_app(cx, |app, w, cx| {
        assert!(app.config.terminal_failure_sound, "on by default");
        app.terminal.update(cx, |t, _| {
            t.set_shell(Some("bash".into()));
            t.set_shell_env(hermetic_home);
        });
        app.on_toggle_terminal(&crate::app::ToggleTerminal, w, cx);
    });
    h.click("terminal-shell", cx);
    assert!(
        h.has("terminal-failure-sound", cx),
        "switch is in the dialog"
    );
    h.click("terminal-failure-sound", cx);
    h.with_app(cx, |app, _, cx| {
        assert!(!app.config.terminal_failure_sound);
        assert!(!app.terminal.read(cx).failure_sound());
    });
    let say = |line: String, cx: &mut TestAppContext| {
        h.with_app(cx, |app, _, cx| {
            app.terminal
                .update(cx, |t, cx| t.run_line_for_test(&line, cx))
        });
    };
    let marker = |name: &str| h.dir.path().join(name);
    // Pump the app while waiting: the terminal's reader runs on the test thread.
    let until = |path: PathBuf, cx: &mut TestAppContext| {
        h.wait_for(cx, "marker file", |_| path.exists());
    };
    let settle = |cx: &mut TestAppContext| {
        let ticks = std::cell::Cell::new(0);
        h.wait_for(cx, "settle", |_| {
            ticks.set(ticks.get() + 1);
            ticks.get() > 60
        });
    };
    // Prove the shell is up (hooks loaded) before the real commands.
    say(format!("echo up > {}", marker("up").display()), cx);
    until(marker("up"), cx);
    let before = crate::notify::failure_sounds_for_test();
    // One line per command: a multi-line paste would be a single command.
    say("false".into(), cx);
    say(format!("echo one > {}", marker("one").display()), cx);
    until(marker("one"), cx);
    settle(cx);
    assert_eq!(
        crate::notify::failure_sounds_for_test(),
        before,
        "muted shell tab stays silent"
    );
    // Back on: the same tab sounds again.
    h.click("terminal-failure-sound", cx);
    h.with_app(cx, |app, _, cx| {
        assert!(app.config.terminal_failure_sound);
        assert!(app.terminal.read(cx).failure_sound());
    });
    say("false".into(), cx);
    say(format!("echo two > {}", marker("two").display()), cx);
    until(marker("two"), cx);
    settle(cx);
    assert_eq!(crate::notify::failure_sounds_for_test(), before + 1);
}

/// Agent settings: the sound switch is on by default; off silences a failing
/// agent command and is saved to the config.
#[gpui_kit::test]
fn agent_failure_sound_can_be_turned_off(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    h.open_folder(h.dir.path(), cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);
    h.click("agent-settings-button", cx);
    assert!(
        h.has("agent-settings-failure-sound", cx),
        "switch in settings"
    );
    h.with_app(cx, |app, _, cx| {
        assert!(app.config.agent.failure_sound, "on by default");
        let panel = app.agent.clone().expect("agent");
        assert!(panel.read(cx).settings().failure_sound);
    });
    h.click("agent-settings-failure-sound", cx);
    h.with_app(cx, |app, _, cx| {
        assert!(!app.config.agent.failure_sound, "saved to the config");
        let panel = app.agent.clone().expect("agent");
        assert!(!panel.read(cx).settings().failure_sound);
    });
    h.press("escape", cx);
    let before = crate::notify::failure_sounds_for_test();
    h.ask("fail", cx);
    assert_eq!(crate::notify::failure_sounds_for_test(), before, "muted");
}

/// Agent settings: "Check for update" asks npm (stubbed here) and offers the
/// newer adapter as an Update button; an up-to-date answer offers none.
#[gpui_kit::test]
fn agent_settings_offers_a_newer_claude_adapter(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::with_config(AppConfig::default(), cx);
    let folder = h.folder("proj");
    remember_workspace_agent(&h, &folder, "claude", cx);
    h.open_folder(&folder, cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);
    h.click("agent-settings-button", cx);
    let offer = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            h.app
                .read(cx)
                .agent
                .clone()
                .unwrap()
                .read(cx)
                .adapter_offer_for_test()
        })
    };
    assert!(h.has("agent-settings-claude-adapter-check", cx));
    assert_eq!(offer(cx), None);

    *crate::acp::TEST_LATEST_CLAUDE.lock().unwrap() = Some(crate::acp::CLAUDE_VERSION.into());
    h.click("agent-settings-claude-adapter-check", cx);
    h.wait_for(cx, "check finished", |cx| {
        cx.read(|cx| {
            h.app
                .read(cx)
                .agent
                .clone()
                .unwrap()
                .read(cx)
                .adapter_check_done_for_test()
        })
    });
    assert_eq!(offer(cx), None, "same version offers nothing");

    *crate::acp::TEST_LATEST_CLAUDE.lock().unwrap() = Some("99.0.0".into());
    h.click("agent-settings-claude-adapter-check", cx);
    h.wait_for(cx, "update offered", |cx| {
        offer(cx).as_deref() == Some("99.0.0")
    });
    *crate::acp::TEST_LATEST_CLAUDE.lock().unwrap() = None;
}

/// A command the agent runs that fails plays the failure sound while the
/// turn is live; the same update arriving outside a turn (replayed history)
/// stays silent.
#[gpui_kit::test]
fn a_failed_agent_command_plays_the_failure_sound(cx: &mut TestAppContext) {
    use agent_client_protocol::schema::v1::{
        SessionUpdate, ToolCall, ToolCallStatus, ToolCallUpdate, ToolCallUpdateFields, ToolKind,
    };
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    h.open_folder(h.dir.path(), cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);
    let before = crate::notify::failure_sounds_for_test();

    h.ask("fail", cx);
    assert_eq!(crate::notify::failure_sounds_for_test(), before + 1);
    h.ask("hello", cx);
    assert_eq!(
        crate::notify::failure_sounds_for_test(),
        before + 1,
        "a normal turn is silent"
    );

    // Outside a running turn (history replay, nothing live): silent.
    let panel = cx.read(|cx| h.app.read(cx).agent.clone()).unwrap();
    panel.update(cx, |panel, cx| {
        let call = ToolCall::new("old", "ls /nope").kind(ToolKind::Execute);
        panel.apply_update_for_test(SessionUpdate::ToolCall(call), cx);
        panel.apply_update_for_test(
            SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
                "old",
                ToolCallUpdateFields::new().status(ToolCallStatus::Failed),
            )),
            cx,
        );
    });
    assert_eq!(crate::notify::failure_sounds_for_test(), before + 1);
}

#[gpui_kit::test]
fn plain_terminals_get_the_project_jdk_env(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let proj = h.folder("proj");
    std::fs::write(proj.join("pom.xml"), "<project/>").unwrap();
    h.open_folder(&proj, cx);
    let jdk = fake_jdk(&h, "jdk17", "17.0.9");
    h.with_app(cx, |app, window, cx| app.register_jdk(&jdk, window, cx));
    let env = cx.read(|cx| h.app.read(cx).terminal.read(cx).shell_env().to_vec());
    let home = jdk.canonicalize().unwrap().to_string_lossy().into_owned();
    assert!(env.contains(&("JAVA_HOME".to_string(), home)));
    assert!(env.iter().any(|(k, v)| k == "PATH" && v.contains("jdk17")));
}

#[gpui_kit::test]
fn new_run_configuration_dialog_opens_from_the_menu(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let proj = h.folder("proj");
    std::fs::write(proj.join("pom.xml"), "<project/>").unwrap();
    h.open_folder(&proj, cx);
    h.click("sidebar-java", cx);
    h.click("java-config-add-0", cx);
    assert!(h.has("java-config-save", cx));
    assert!(h.has("java-config-cancel", cx));
}

#[gpui_kit::test]
fn maven_settings_dialog_saves_and_persists_the_two_options(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let proj = h.folder("proj");
    std::fs::write(proj.join("pom.xml"), "<project/>").unwrap();
    let settings = proj.join("settings.xml");
    std::fs::write(&settings, "<settings/>").unwrap();
    h.open_folder(&proj, cx);
    h.click("sidebar-java", cx);
    h.click("java-maven-options", cx);
    assert!(h.has("java-maven-save", cx));
    assert!(h.has("java-maven-cancel", cx));
    let repo = proj.join("repo");
    h.with_app(cx, |app, window, cx| {
        app.save_maven_options(
            &settings.to_string_lossy(),
            &repo.to_string_lossy(),
            window,
            cx,
        );
    });
    let (saved, session) = h.with_app(cx, |app, _, _| {
        let key = app.workspace.session_key().unwrap();
        (
            app.java_maven.clone(),
            app.config.session(&key).cloned().unwrap_or_default(),
        )
    });
    assert_eq!(saved.settings.as_deref(), Some(settings.as_path()));
    assert_eq!(saved.repo.as_deref(), Some(repo.as_path()));
    assert_eq!(session.java_maven_repo.as_deref(), Some(repo.as_path()));
    // A missing settings file is refused, nothing changes.
    h.with_app(cx, |app, window, cx| {
        app.save_maven_options("/no/such/settings.xml", "", window, cx);
    });
    h.with_app(cx, |app, _, _| {
        assert_eq!(app.java_maven.repo.as_deref(), Some(repo.as_path()))
    });
}

#[gpui_kit::test]
fn service_run_options_dialog_opens_and_saves(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let proj = h.folder("proj");
    std::fs::write(proj.join("pom.xml"), "<project/>").unwrap();
    h.open_folder(&proj, cx);
    h.with_app(cx, |app, _, cx| {
        app.java_services = vec![crate::java_tasks::Service {
            main: crate::java_tasks::MainClass {
                file: proj.join("App.java"),
                qualified: "App".into(),
            },
            spring: true,
            module: None,
            project: proj.clone(),
            test: false,
        }];
        cx.notify();
    });
    h.click("sidebar-java", cx);
    h.click("java-service-0-options", cx);
    assert!(h.has("java-options-save", cx));
    let key = h.with_app(cx, |app, _, _| app.java_services[0].group_key());
    h.with_app(cx, |app, _, cx| {
        app.save_service_options(
            &key,
            crate::config::RunOptions {
                vm_options: "-Xmx1g".into(),
                ..Default::default()
            },
            cx,
        );
    });
    h.with_app(cx, |app, _, _| {
        assert_eq!(app.java_service_options[&key].vm_options, "-Xmx1g")
    });
    let stored = h.with_app(cx, |app, _, _| {
        let k = app.workspace.session_key().unwrap();
        app.config
            .session(&k)
            .map(|s| s.java_service_options.clone())
    });
    assert_eq!(stored.unwrap()[&key].vm_options, "-Xmx1g");
    // The Save button itself (not just the method) stores what the dialog shows.
    h.click("java-options-cancel", cx);
    h.click("sidebar-java", cx);
    h.click("java-service-0-options", cx);
    h.with_app(cx, |app, _, _| app.java_service_options.clear());
    h.click("java-options-save", cx);
    let stored = h.with_app(cx, |app, _, _| app.java_service_options.get(&key).cloned());
    assert_eq!(stored.map(|o| o.vm_options).as_deref(), Some("-Xmx1g"));
}

#[gpui_kit::test]
fn env_editors_reset_to_defaults_and_save_global_and_service_lists(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let proj = h.folder("proj");
    std::fs::write(proj.join("pom.xml"), "<project/>").unwrap();
    h.open_folder(&proj, cx);
    h.with_app(cx, |app, _, cx| {
        app.java_services = vec![crate::java_tasks::Service {
            main: crate::java_tasks::MainClass {
                file: proj.join("App.java"),
                qualified: "App".into(),
            },
            spring: true,
            module: None,
            project: proj.clone(),
            test: false,
        }];
        cx.notify();
    });
    // Per-service list: Load Nacos template seeds the four placeholder variables.
    h.click("sidebar-java", cx);
    h.click("java-service-0-options", cx);
    assert!(h.has("service-env-import-file", cx) && h.has("service-env-import-text", cx));
    h.click("service-env-reset", cx);
    h.click("service-env-add", cx); // a blank row is ignored
    h.click("java-options-save", cx);
    let key = h.with_app(cx, |app, _, _| app.java_services[0].group_key());
    let saved = h.with_app(cx, |app, _, _| app.java_service_options[&key].env.clone());
    assert_eq!(saved, crate::env_vars::nacos_template());
    // Global list, reached from the Services section.
    h.click("sidebar-java", cx);
    h.click("java-global-env", cx);
    h.click("global-env-reset", cx);
    h.click("global-env-save", cx);
    let global = h.with_app(cx, |app, _, _| app.config.java.env.clone());
    assert_eq!(global, crate::env_vars::nacos_template());
    // The effective environment is part of the service dialog itself.
    h.click("sidebar-java", cx);
    h.click("java-service-0-options", cx);
    // The section is painted with the dialog (no click target, so the harness
    // cannot look it up by id); the four saved rows must not make it panic.
    assert!(h.has("service-env-reset", cx), "dialog open");
}

/// The launched process gets the merged env (service over global, disabled
/// entries absent) and nothing of it is on the command line; changing it
/// afterwards flags the running service "restart required".
#[cfg(unix)]
#[gpui_kit::test]
fn service_env_reaches_the_process_and_flags_restart(cx: &mut TestAppContext) {
    use crate::env_vars::EnvVar;
    let h = Harness::new(cx);
    h.folder("ws");
    let a = spring_service(&h, "alpha", 8081);
    std::fs::write(
        a.join("mvnw"),
        "#!/bin/sh\ntrap 'exit 0' INT TERM\necho \"$*\" > args.txt\n\
         echo \"$NACOS_ADDR|$NACOS_USER|${ISENGARD_TEST_OFF-unset}|$WITH_EQ\" > env.txt\n\
         echo 'Tomcat started on port 8081 (http)'\nwhile true; do sleep 0.1; done\n",
    )
    .unwrap();
    open_services(&h, 1, cx);
    let key = cx.read(|cx| h.app.read(cx).java_services[0].group_key());
    let off = EnvVar {
        enabled: false,
        ..EnvVar::new("ISENGARD_TEST_OFF", "hunter2")
    };
    h.with_app(cx, |app, _, cx| {
        app.save_global_env(
            vec![
                EnvVar::new("NACOS_ADDR", "http://global:1"),
                EnvVar::new("NACOS_USER", "your-nacos-user"),
                off.clone(),
            ],
            cx,
        );
        app.save_service_options(
            &key,
            crate::config::RunOptions {
                env: vec![
                    EnvVar::new("NACOS_ADDR", "http://svc:2"),
                    EnvVar::new("WITH_EQ", "a=b c:d/e"),
                ],
                ..Default::default()
            },
            cx,
        );
    });
    h.with_app(cx, |app, window, cx| app.run_java_service(0, window, cx));
    let env = wait_for(&a.join("env.txt"));
    assert_eq!(env.trim(), "http://svc:2|your-nacos-user|unset|a=b c:d/e");
    let args = std::fs::read_to_string(a.join("args.txt")).unwrap();
    assert!(
        !args.contains("svc:2") && !args.contains("NACOS") && !args.contains("hunter2"),
        "env leaked onto the command line: {args}"
    );
    wait_for_running(&h, 1, cx);
    assert!(!h.with_app(cx, |app, _, _| app.env_restart_required(&key)));
    h.with_app(cx, |app, _, cx| {
        app.save_global_env(vec![EnvVar::new("NACOS_USER", "other")], cx)
    });
    assert!(h.with_app(cx, |app, _, _| app.env_restart_required(&key)));
    h.click("sidebar-java", cx);
    assert!(h.has("java-service-0-restart-required", cx));
    stop_everything(&h, cx);
}

#[gpui_kit::test]
fn tree_shows_a_java_package_chain_on_one_row(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let proj = h.folder("proj");
    let pkg = proj.join("src/main/java/co/istad/rathpanha/ecommerce/gateway");
    std::fs::create_dir_all(&pkg).unwrap();
    std::fs::write(pkg.join("AuthController.java"), "class AuthController {}").unwrap();
    std::fs::create_dir_all(proj.join("src/main/resources")).unwrap();
    h.open_folder(&proj, cx);
    h.with_app(cx, |app, _, cx| {
        app.file_tree.expand_paths(std::slice::from_ref(&pkg), cx)
    });
    let labels = h.with_app(cx, |app, _, cx| app.file_tree.visible_labels(cx));
    assert!(
        labels.contains(&"co.istad.rathpanha.ecommerce.gateway".to_string()),
        "{labels:?}"
    );
    assert!(labels.contains(&"AuthController.java".to_string()));
    assert!(
        !labels.contains(&"istad".to_string()),
        "no per-segment rows"
    );
    assert!(
        labels.contains(&"java".to_string()),
        "source root stays alone"
    );
}

#[cfg(unix)]
#[gpui_kit::test]
fn run_menu_lists_every_service_without_opening_a_file(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let ws = h.folder("ecommerce");
    let gateway = maven_project(&h, "ecommerce/gateway", "echo \"$*\" > ran.txt");
    std::fs::write(
        gateway.join("pom.xml"),
        "<artifactId>spring-boot-starter</artifactId>",
    )
    .unwrap();
    std::fs::create_dir_all(gateway.join("src/main/java/co")).unwrap();
    std::fs::write(
        gateway.join("src/main/java/co/GatewayServiceApplication.java"),
        "package co;\n@SpringBootApplication\nclass GatewayServiceApplication { public static void main(String[] a) {} }",
    )
    .unwrap();
    // Same project as the gateway: services are grouped by project first.
    let orders = h.folder("ecommerce/gateway/src/main/java");
    std::fs::write(
        orders.join("OrderApplication.java"),
        "class OrderApplication { public static void main(String[] a) {} }",
    )
    .unwrap();
    h.open_folder(&ws, cx);
    let jdk = fake_jdk(&h, "jdk21", "21.0.2");
    h.with_app(cx, |app, window, cx| app.register_jdk(&jdk, window, cx));
    for _ in 0..50 {
        if cx.read(|cx| h.app.read(cx).java_services.len()) == 2 {
            break;
        }
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    h.click("sidebar-java", cx);
    assert!(h.has("java-service-0", cx), "services are listed up front");
    assert!(h.has("java-service-1", cx));
    let first = cx.read(|cx| h.app.read(cx).java_services[0].name().to_string());
    assert_eq!(first, "GatewayServiceApplication", "Spring Boot apps first");

    h.click("java-service-0", cx);
    assert_eq!(
        wait_for(&gateway.join("ran.txt")).trim(),
        "spring-boot:run -Dspring-boot.run.main-class=co.GatewayServiceApplication"
    );
}

#[cfg(unix)]
#[gpui_kit::test]
fn reactor_service_runs_spring_boot_and_does_not_package_itself(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let root = maven_project(&h, "shop", "echo \"$*\" >> ran.txt");
    std::fs::write(root.join("pom.xml"), "<module>app</module>").unwrap();
    std::fs::create_dir_all(root.join("app/src/main/java")).unwrap();
    std::fs::write(
        root.join("app/pom.xml"),
        "<artifactId>spring-boot-maven-plugin</artifactId>",
    )
    .unwrap();
    std::fs::write(
        root.join("app/src/main/java/ShopApplication.java"),
        "@SpringBootApplication\nclass ShopApplication { public static void main(String[] a) {} }",
    )
    .unwrap();
    h.open_folder(&root, cx);
    let jdk = fake_jdk(&h, "jdk21", "21.0.2");
    h.with_app(cx, |app, window, cx| app.register_jdk(&jdk, window, cx));
    for _ in 0..50 {
        if cx.read(|cx| h.app.read(cx).java_services.len()) == 1 {
            break;
        }
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    h.click("sidebar-java", cx);
    h.click("java-service-0", cx);
    pump_until(cx, "the build and the run", |_| {
        std::fs::read_to_string(root.join("ran.txt")).is_ok_and(|r| r.lines().count() == 2)
    });
    let ran = std::fs::read_to_string(root.join("ran.txt")).unwrap();
    assert_eq!(
        ran.lines().collect::<Vec<_>>(),
        [
            "-pl .,app,!app -am install -DskipTests",
            "-pl app spring-boot:run -Dspring-boot.run.main-class=ShopApplication",
        ]
    );
}

#[cfg(unix)]
#[gpui_kit::test]
fn running_service_shows_port_and_stop_until_it_exits(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let proj = maven_project(
        &h,
        "svc",
        "trap 'echo stopped > stopped.txt; exit 0' INT\necho 'Tomcat started on port 8080 (http)'\necho up > up.txt\nwhile true; do sleep 0.1; done",
    );
    std::fs::write(
        proj.join("pom.xml"),
        "<artifactId>spring-boot-starter</artifactId>",
    )
    .unwrap();
    std::fs::create_dir_all(proj.join("src/main/java")).unwrap();
    std::fs::write(
        proj.join("src/main/java/ShopApplication.java"),
        "@SpringBootApplication\nclass ShopApplication { public static void main(String[] a) {} }",
    )
    .unwrap();
    h.open_folder(&proj, cx);
    let jdk = fake_jdk(&h, "jdk21", "21.0.2");
    h.with_app(cx, |app, window, cx| app.register_jdk(&jdk, window, cx));
    for _ in 0..50 {
        if cx.read(|cx| !h.app.read(cx).java_services.is_empty()) {
            break;
        }
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    h.with_app(cx, |app, window, cx| app.run_java_service(0, window, cx));
    wait_for(&proj.join("up.txt"));
    // The terminal reader runs async; let it deliver the port.
    fn running(h: &Harness, cx: &mut TestAppContext) -> Vec<crate::terminal::panel::RunningTask> {
        cx.read(|cx| h.app.read(cx).terminal.read(cx).running_tasks())
    }
    for _ in 0..100 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(10));
        cx.run_until_parked();
        if running(&h, cx).first().and_then(|t| t.port).is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let tasks = running(&h, cx);
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].title, "ShopApplication");
    assert_eq!(tasks[0].port, Some(8080));

    h.click("sidebar-java", cx);
    let id = tasks[0].id;
    assert!(h.has("java-stop-all", cx), "Stop all is in the menu");
    let stop: &'static str = Box::leak(format!("java-running-stop-{id}").into_boxed_str());
    assert!(!h.has(stop, cx), "instances stay folded until expanded");
    h.click("java-service-0-toggle", cx);
    assert!(h.has(stop, cx));
    h.click(stop, cx);
    assert_eq!(wait_for(&proj.join("stopped.txt")).trim(), "stopped");
    for _ in 0..100 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(10));
        cx.run_until_parked();
        if running(&h, cx).is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(
        running(&h, cx).is_empty(),
        "an exited service leaves the Running list"
    );
}

#[gpui_kit::test]
fn test_services_hide_behind_a_tests_row(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let proj = h.folder("proj");
    h.open_folder(&proj, cx);
    h.with_app(cx, |app, _, cx| {
        let svc = |name: &str, test: bool| crate::java_tasks::Service {
            main: crate::java_tasks::MainClass {
                file: proj.join(format!("{name}.java")),
                qualified: name.into(),
            },
            spring: false,
            module: None,
            project: proj.clone(),
            test,
        };
        app.java_services = vec![svc("App", false), svc("Smoke", true)];
        cx.notify();
    });
    h.click("sidebar-java", cx);
    assert!(h.has("java-service-0", cx));
    assert!(h.has("java-tests-1", cx), "a collapsed Tests row");
    assert!(!h.has("java-service-1", cx), "test classes start hidden");
    h.click("java-tests-1-toggle", cx);
    assert!(h.has("java-service-1", cx), "the Tests row opens");
}

#[gpui_kit::test]
fn long_services_menu_scrolls(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let proj = h.folder("many");
    h.open_folder(&proj, cx);
    h.with_app(cx, |app, _, cx| {
        app.java_services = (0..40)
            .map(|i| crate::java_tasks::Service {
                main: crate::java_tasks::MainClass {
                    file: proj.join(format!("S{i}.java")),
                    qualified: format!("S{i}"),
                },
                spring: false,
                module: None,
                project: proj.clone(),
                test: false,
            })
            .collect();
        cx.notify();
    });
    h.click("sidebar-java", cx);
    let top = |h: &Harness, cx: &mut TestAppContext| {
        cx.update_window(h.window.into(), |_, window, cx| {
            window.render_frame(cx);
            window
                .try_find("java-service-0")
                .map(|e| e.bounds().origin.y)
        })
        .unwrap()
    };
    let before = top(&h, cx).expect("first service row");
    cx.update_window(h.window.into(), |_, window, cx| {
        window.scroll(
            "java-service-1",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(-120.))),
            cx,
        )
    })
    .unwrap();
    cx.run_until_parked();
    let after = top(&h, cx).expect("row still rendered");
    assert!(after < before, "list scrolled: {before:?} -> {after:?}");
}

#[gpui_kit::test]
fn long_chat_history_scrolls(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    let proj = h.folder("chatty");
    h.with_app(cx, |app, _, _| {
        let chats = (0..30)
            .map(|i| crate::config::AgentChat {
                id: format!("c{i}"),
                title: format!("Chat number {i}"),
                updated: 1_000 - i,
                file_changes: Vec::new(),
            })
            .collect();
        let mut session = crate::config::WorkspaceSession::default();
        session.set_agent_slot(
            &crate::acp::agent_slot_id(&app.config.agent),
            crate::config::AgentSlotSession {
                chats,
                ..Default::default()
            },
        );
        app.config
            .put_session(proj.to_string_lossy().into_owned(), session);
    });
    h.open_folder(&proj, cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);
    h.click("agent-history-button", cx);
    let row = |id: &'static str, cx: &mut TestAppContext| {
        cx.update_window(h.window.into(), |_, window, cx| {
            window.render_frame(cx);
            window.try_find(id).map(|e| e.bounds())
        })
        .unwrap()
    };
    let first = row("agent-chat-c0", cx).expect("first chat row");
    h.wheel(first.center(), -5_000., cx);
    let after = row("agent-chat-c0", cx).expect("row still rendered");
    assert!(
        after.origin.y < first.origin.y,
        "list scrolled: {:?} -> {:?}",
        first.origin.y,
        after.origin.y
    );
    // Scrolled to the end, the oldest chat sits inside the popup's viewport.
    let last = row("agent-chat-c29", cx).expect("last chat row");
    assert!(
        last.bottom() <= first.origin.y + gpui_kit::px(360.),
        "last row reachable: {last:?}"
    );
}

/// A Spring Boot module `ws/<name>` whose `mvnw` pretends to be a server on
/// `port` and stops (writing `stopped.txt`) on INT / TERM.
#[cfg(unix)]
fn spring_service(h: &Harness, name: &str, port: u16) -> PathBuf {
    let module = maven_project(
        h,
        &format!("ws/{name}"),
        &format!(
            "trap 'sleep 0.5; echo stopped > stopped.txt; exit 0' INT TERM\necho \"$*\" >> args.txt\necho 'Tomcat started on port {port} (http)'\necho up > up.txt\nwhile true; do sleep 0.1; done"
        ),
    );
    std::fs::write(
        module.join("pom.xml"),
        "<artifactId>spring-boot-starter</artifactId>",
    )
    .unwrap();
    std::fs::create_dir_all(module.join("src/main/java")).unwrap();
    std::fs::write(
        module.join("src/main/java/App.java"),
        format!(
            "@SpringBootApplication\nclass {}App {{ public static void main(String[] a) {{}} }}",
            name
        ),
    )
    .unwrap();
    module
}

/// Opens `ws` with a JDK registered and waits for the service scan.
#[cfg(unix)]
fn open_services(h: &Harness, expected: usize, cx: &mut TestAppContext) -> PathBuf {
    let ws = h.dir.path().join("ws");
    h.open_folder(&ws, cx);
    let jdk = fake_jdk(h, "jdk21", "21.0.2");
    h.with_app(cx, |app, window, cx| app.register_jdk(&jdk, window, cx));
    for _ in 0..100 {
        if cx.read(|cx| h.app.read(cx).java_services.len()) == expected {
            break;
        }
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    ws
}

#[cfg(unix)]
fn running_tasks(h: &Harness, cx: &mut TestAppContext) -> Vec<crate::terminal::panel::RunningTask> {
    cx.read(|cx| h.app.read(cx).terminal.read(cx).running_tasks())
}

/// Lets terminal output arrive (the PTY reader polls on the test clock).
#[cfg(unix)]
fn settle(cx: &mut TestAppContext) {
    for _ in 0..20 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(10));
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[cfg(unix)]
fn stop_everything(h: &Harness, cx: &mut TestAppContext) {
    h.with_app(cx, |app, _, cx| {
        app.terminal.update(cx, |t, _| t.terminate_all())
    });
}

#[cfg(unix)]
#[gpui_kit::test]
fn start_all_runs_every_service_and_keeps_the_menu_open(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.folder("ws");
    let a = spring_service(&h, "alpha", 8081);
    let b = spring_service(&h, "beta", 8082);
    open_services(&h, 2, cx);

    h.click("sidebar-java", cx);
    assert!(h.has("java-start-all", cx));
    h.click("java-start-all", cx);
    wait_for(&a.join("up.txt"));
    wait_for(&b.join("up.txt"));
    settle(cx);
    assert!(h.has("java-section-services", cx), "the panel stays");
    assert_eq!(running_tasks(&h, cx).len(), 2);

    // Nothing left to start: no duplicate tabs.
    h.click("java-start-all", cx);
    settle(cx);
    assert_eq!(running_tasks(&h, cx).len(), 2);
    stop_everything(&h, cx);
}

#[cfg(unix)]
#[gpui_kit::test]
fn start_all_skips_services_unticked_in_the_menu(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.folder("ws");
    let a = spring_service(&h, "alpha", 8081);
    let b = spring_service(&h, "beta", 8082);
    open_services(&h, 2, cx);
    let beta = cx.read(|cx| {
        h.app
            .read(cx)
            .java_services
            .iter()
            .position(|s| s.main.file.starts_with(&b))
            .unwrap()
    });

    h.click("sidebar-java", cx);
    h.click(
        Box::leak(format!("java-service-{beta}-start-all").into_boxed_str()),
        cx,
    );
    let key = cx.read(|cx| h.app.read(cx).java_services[beta].group_key());
    let saved = cx.read(|cx| {
        let app = h.app.read(cx);
        let session = app.workspace.session_key().unwrap();
        app.config
            .session(&session)
            .map(|s| s.java_skip_start_all.clone())
    });
    assert_eq!(saved, Some(vec![key]), "kept per folder / workspace");

    h.click("java-start-all", cx);
    wait_for(&a.join("up.txt"));
    settle(cx);
    assert_eq!(running_tasks(&h, cx).len(), 1, "only alpha started");
    assert!(!b.join("up.txt").exists(), "beta stays out of Start all");
    stop_everything(&h, cx);
}

#[cfg(unix)]
#[gpui_kit::test]
fn clicking_a_running_service_keeps_the_menu_open(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.folder("ws");
    let a = spring_service(&h, "alpha", 8081);
    open_services(&h, 1, cx);
    h.with_app(cx, |app, window, cx| app.run_java_service(0, window, cx));
    wait_for(&a.join("up.txt"));
    settle(cx);
    let id = running_tasks(&h, cx)[0].id;

    h.click("sidebar-java", cx);
    h.click("java-service-0-toggle", cx);
    let row: &'static str = Box::leak(format!("java-running-{id}").into_boxed_str());
    h.click(row, cx);
    assert!(h.has("java-section-services", cx), "the panel stays");
    stop_everything(&h, cx);
}

/// Settles until `n` instances run (their output arrives on the test clock).
#[cfg(unix)]
fn wait_for_running(h: &Harness, n: usize, cx: &mut TestAppContext) {
    for _ in 0..200 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(10));
        cx.run_until_parked();
        if running_tasks(h, cx).len() == n && running_tasks(h, cx).iter().all(|t| t.port.is_some())
        {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("never reached {n} running instances");
}

#[cfg(unix)]
#[gpui_kit::test]
fn a_second_start_only_focuses_the_running_service_by_default(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.folder("ws");
    let a = spring_service(&h, "alpha", 8081);
    open_services(&h, 1, cx);
    h.with_app(cx, |app, window, cx| app.run_java_service(0, window, cx));
    wait_for(&a.join("up.txt"));
    wait_for_running(&h, 1, cx);

    h.with_app(cx, |app, window, cx| app.run_java_service(0, window, cx));
    settle(cx);
    assert_eq!(running_tasks(&h, cx).len(), 1, "no second instance");
    assert_eq!(
        std::fs::read_to_string(a.join("args.txt"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    stop_everything(&h, cx);
}

#[cfg(unix)]
#[gpui_kit::test]
fn allow_multiple_instances_starts_numbered_instances_on_a_free_port(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.folder("ws");
    let a = spring_service(&h, "alpha", 8081);
    open_services(&h, 1, cx);
    h.click("sidebar-java", cx);
    h.click("java-service-0-options", cx);
    h.click("service-multi", cx);
    h.click("java-options-save", cx);
    let key = cx.read(|cx| h.app.read(cx).java_services[0].group_key());
    assert!(cx.read(|cx| h.app.read(cx).java_multi_services.contains(&key)));
    let saved = cx.read(|cx| {
        let app = h.app.read(cx);
        let session = app.workspace.session_key().unwrap();
        app.config
            .session(&session)
            .map(|s| s.java_multi_services.clone())
    });
    assert_eq!(saved, Some(vec![key]), "kept per folder / workspace");

    h.with_app(cx, |app, window, cx| {
        app.run_java_service(0, window, cx);
        app.run_java_service(0, window, cx);
    });
    wait_for_running(&h, 2, cx);
    let tasks = running_tasks(&h, cx);
    assert_eq!(tasks[0].title, "App");
    assert_eq!(tasks[1].title, "App (2)");
    assert_eq!(tasks[0].group, tasks[1].group, "one service, two instances");
    let args = std::fs::read_to_string(a.join("args.txt")).unwrap();
    let lines: Vec<&str> = args.lines().collect();
    assert_eq!(lines.len(), 2);
    // Both shells start at once, so the file order is not the start order.
    let moved: Vec<&&str> = lines
        .iter()
        .filter(|l| l.contains("-Dspring-boot.run.arguments=--server.port=0"))
        .collect();
    assert_eq!(
        moved.len(),
        1,
        "only the extra instance takes a free port: {lines:?}"
    );
    assert_eq!(
        lines.iter().filter(|l| l.contains("server.port")).count(),
        1,
        "the first instance keeps its configured port"
    );
    stop_everything(&h, cx);
}

#[cfg(unix)]
#[gpui_kit::test]
fn multiple_instances_are_a_per_service_choice(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.folder("ws");
    let a = spring_service(&h, "alpha", 8081);
    let b = spring_service(&h, "beta", 8082);
    open_services(&h, 2, cx);
    let (alpha, beta) = cx.read(|cx| {
        let services = h.app.read(cx).java_services.clone();
        let find = |dir: &Path| {
            services
                .iter()
                .position(|s| s.main.file.starts_with(dir))
                .unwrap()
        };
        (find(&a), find(&b))
    });
    let alpha_key = cx.read(|cx| h.app.read(cx).java_services[alpha].group_key());
    h.with_app(cx, |app, _, cx| app.set_java_multi(&alpha_key, true, cx));

    h.with_app(cx, |app, window, cx| {
        for _ in 0..2 {
            app.run_java_service(alpha, window, cx);
            app.run_java_service(beta, window, cx);
        }
    });
    wait_for(&a.join("up.txt"));
    wait_for(&b.join("up.txt"));
    settle(cx);
    let count = |dir: &Path| {
        std::fs::read_to_string(dir.join("args.txt"))
            .map(|t| t.lines().count())
            .unwrap_or(0)
    };
    assert_eq!(count(&a), 2, "alpha is ticked: two instances");
    assert_eq!(
        count(&b),
        1,
        "beta is not: the second start only focuses it"
    );
    stop_everything(&h, cx);
}

#[cfg(unix)]
#[gpui_kit::test]
fn only_the_play_button_starts_a_service_and_the_menu_stays_open(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.folder("ws");
    let a = spring_service(&h, "alpha", 8081);
    let b = spring_service(&h, "beta", 8082);
    open_services(&h, 2, cx);
    h.click("sidebar-java", cx);

    // Clicking the row (not its play button) starts nothing.
    h.click("java-service-0-row", cx);
    settle(cx);
    assert!(running_tasks(&h, cx).is_empty());
    assert!(!a.join("up.txt").exists() && !b.join("up.txt").exists());

    // Play starts it and leaves the menu open for the next one.
    h.click("java-service-0", cx);
    assert!(h.has("java-section-services", cx), "the panel stays");
    h.click("java-service-1", cx);
    assert!(h.has("java-section-services", cx), "still there");
    wait_for(&a.join("up.txt"));
    wait_for(&b.join("up.txt"));
    settle(cx);
    assert_eq!(
        running_tasks(&h, cx).len(),
        2,
        "both started from one open menu"
    );
    stop_everything(&h, cx);
}

/// Pumps the test clock until `done` holds (or fails after ~4s).
#[cfg(unix)]
fn pump_until(
    cx: &mut TestAppContext,
    what: &str,
    mut done: impl FnMut(&mut TestAppContext) -> bool,
) {
    for _ in 0..200 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(10));
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("timed out waiting for {what}");
}

#[cfg(unix)]
#[gpui_kit::test]
fn a_service_is_starting_until_it_is_ready(cx: &mut TestAppContext) {
    use crate::terminal::panel::TaskPhase;
    let h = Harness::new(cx);
    h.folder("ws");
    let a = maven_project(
        &h,
        "ws/slow",
        "trap 'exit 0' INT TERM\nsleep 1\necho 'Tomcat started on port 8085 (http)'\necho up > up.txt\nwhile true; do sleep 0.1; done",
    );
    std::fs::write(
        a.join("pom.xml"),
        "<artifactId>spring-boot-starter</artifactId>",
    )
    .unwrap();
    std::fs::create_dir_all(a.join("src/main/java")).unwrap();
    std::fs::write(
        a.join("src/main/java/Slow.java"),
        "@SpringBootApplication\nclass Slow { public static void main(String[] a) {} }",
    )
    .unwrap();
    open_services(&h, 1, cx);
    h.with_app(cx, |app, window, cx| app.run_java_service(0, window, cx));
    assert_eq!(
        running_tasks(&h, cx)[0].phase,
        TaskPhase::Starting,
        "spinner while starting"
    );
    assert!(
        cx.read(|cx| h.app.read(cx).java_launching.is_empty()),
        "the tab exists"
    );

    wait_for(&a.join("up.txt"));
    pump_until(cx, "the port", |cx| running_tasks(&h, cx)[0].port.is_some());
    assert_eq!(running_tasks(&h, cx)[0].phase, TaskPhase::Running);
    stop_everything(&h, cx);
}

#[cfg(unix)]
#[gpui_kit::test]
fn stopping_shows_progress_and_closes_the_terminal(cx: &mut TestAppContext) {
    use crate::terminal::panel::TaskPhase;
    let h = Harness::new(cx);
    h.folder("ws");
    let a = spring_service(&h, "alpha", 8081);
    open_services(&h, 1, cx);
    h.with_app(cx, |app, window, cx| app.run_java_service(0, window, cx));
    wait_for(&a.join("up.txt"));
    wait_for_running(&h, 1, cx);
    let id = running_tasks(&h, cx)[0].id;

    h.click("sidebar-java", cx);
    h.click("java-service-0-toggle", cx);
    let stop: &'static str = Box::leak(format!("java-running-stop-{id}").into_boxed_str());
    h.click(stop, cx);
    assert_eq!(
        running_tasks(&h, cx)[0].phase,
        TaskPhase::Stopping,
        "spinner while stopping"
    );

    assert_eq!(wait_for(&a.join("stopped.txt")).trim(), "stopped");
    pump_until(cx, "the terminal to close", |cx| {
        !cx.read(|cx| h.app.read(cx).terminal.read(cx).has_sessions())
    });
    assert!(running_tasks(&h, cx).is_empty());
}

#[cfg(unix)]
#[gpui_kit::test]
fn restart_stops_the_service_and_starts_it_again(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.folder("ws");
    let a = spring_service(&h, "alpha", 8081);
    open_services(&h, 1, cx);
    h.with_app(cx, |app, window, cx| app.run_java_service(0, window, cx));
    wait_for(&a.join("up.txt"));
    wait_for_running(&h, 1, cx);
    let old = running_tasks(&h, cx)[0].id;

    h.click("sidebar-java", cx);
    h.click("java-service-0-restart", cx);
    pump_until(cx, "the new instance", |cx| {
        let tasks = running_tasks(&h, cx);
        tasks.len() == 1 && tasks[0].id != old && tasks[0].port.is_some()
    });
    let started = std::fs::read_to_string(a.join("args.txt")).unwrap();
    assert_eq!(started.lines().count(), 2, "started twice");
    assert_eq!(
        running_tasks(&h, cx)[0].title,
        "App",
        "no (2): the old tab is gone"
    );
    assert!(h.has("java-section-services", cx), "the panel stays");
    stop_everything(&h, cx);
}

#[cfg(unix)]
#[gpui_kit::test]
fn restarting_the_first_instance_keeps_its_port_and_the_extra_one_its_own(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.folder("ws");
    let a = spring_service(&h, "alpha", 8081);
    open_services(&h, 1, cx);
    let key = cx.read(|cx| h.app.read(cx).java_services[0].group_key());
    h.with_app(cx, |app, _, cx| app.set_java_multi(&key, true, cx));
    h.with_app(cx, |app, window, cx| {
        app.run_java_service(0, window, cx);
        app.run_java_service(0, window, cx);
    });
    wait_for_running(&h, 2, cx);
    let first = running_tasks(&h, cx)
        .into_iter()
        .find(|t| !t.extra)
        .expect("a primary instance")
        .id;

    h.with_app(cx, |app, _, cx| app.restart_java_task(first, cx));
    pump_until(cx, "the restarted instance", |cx| {
        let tasks = running_tasks(&h, cx);
        tasks.len() == 2 && tasks.iter().all(|t| t.id != first && t.port.is_some())
    });
    let args = std::fs::read_to_string(a.join("args.txt")).unwrap();
    assert_eq!(args.lines().count(), 3);
    assert_eq!(
        args.lines().filter(|l| l.contains("server.port")).count(),
        1,
        "the restarted primary did not turn into a free-port instance: {args}"
    );
    assert_eq!(running_tasks(&h, cx).iter().filter(|t| t.extra).count(), 1);
    stop_everything(&h, cx);
}

/// A service with no wrapper: `mvn` comes from the JDK's `bin`, so the launch
/// waits for the tool probe and has no tab yet.
#[cfg(unix)]
#[gpui_kit::test]
fn a_double_click_during_a_pending_launch_starts_one_instance(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt;
    let h = Harness::new(cx);
    h.folder("ws");
    let a = spring_service(&h, "alpha", 8081);
    std::fs::remove_file(a.join("mvnw")).unwrap();
    let jdk = fake_jdk(&h, "jdk21", "21.0.2");
    let mvn = jdk.join("bin/mvn");
    std::fs::write(
        &mvn,
        "#!/bin/sh\ntrap 'exit 0' INT TERM\necho \"$*\" >> args.txt\necho 'Tomcat started on port 8080 (http)'\nwhile true; do sleep 0.1; done\n",
    )
    .unwrap();
    std::fs::set_permissions(&mvn, std::fs::Permissions::from_mode(0o755)).unwrap();
    let ws = h.dir.path().join("ws");
    h.open_folder(&ws, cx);
    h.with_app(cx, |app, window, cx| app.register_jdk(&jdk, window, cx));
    pump_until(cx, "the scan", |cx| {
        cx.read(|cx| h.app.read(cx).java_services.len() == 1)
    });

    h.with_app(cx, |app, window, cx| {
        app.run_java_service(0, window, cx);
        assert!(
            !app.java_launching.is_empty(),
            "pending until the tab exists"
        );
        app.run_java_service(0, window, cx);
    });
    pump_until(cx, "the instance", |cx| running_tasks(&h, cx).len() == 1);
    settle(cx);
    assert_eq!(
        running_tasks(&h, cx).len(),
        1,
        "the second click did not start another"
    );
    assert!(cx.read(|cx| h.app.read(cx).java_launching.is_empty()));
    stop_everything(&h, cx);
}

#[cfg(unix)]
#[gpui_kit::test]
fn instances_fold_under_their_service_and_stop_together(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.folder("ws");
    let a = spring_service(&h, "alpha", 8081);
    open_services(&h, 1, cx);
    let key = cx.read(|cx| h.app.read(cx).java_services[0].group_key());
    h.with_app(cx, |app, _, cx| app.set_java_multi(&key, true, cx));
    h.with_app(cx, |app, window, cx| {
        app.run_java_service(0, window, cx);
        app.run_java_service(0, window, cx);
    });
    wait_for(&a.join("up.txt"));
    wait_for_running(&h, 2, cx);
    let ids: Vec<usize> = running_tasks(&h, cx).iter().map(|t| t.id).collect();

    h.click("sidebar-java", cx);
    let row =
        |id: usize| -> &'static str { Box::leak(format!("java-running-{id}").into_boxed_str()) };
    assert!(
        h.has("java-service-0-toggle", cx),
        "one accordion per service"
    );
    assert!(!h.has(row(ids[0]), cx) && !h.has(row(ids[1]), cx), "folded");

    h.click("java-service-0-toggle", cx);
    assert!(
        h.has(row(ids[0]), cx) && h.has(row(ids[1]), cx),
        "both listed"
    );
    h.click("java-service-0-toggle", cx);
    assert!(!h.has(row(ids[0]), cx), "folds again");

    h.click("java-service-0-stop", cx);
    for _ in 0..200 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(10));
        cx.run_until_parked();
        if running_tasks(&h, cx).is_empty() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    stop_everything(&h, cx);
    panic!("Stop on the service must stop every instance");
}

#[cfg(unix)]
#[gpui_kit::test]
fn closing_a_terminal_with_a_running_service_asks_then_stops_it(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.folder("ws");
    let a = spring_service(&h, "alpha", 8081);
    open_services(&h, 1, cx);
    h.with_app(cx, |app, window, cx| app.run_java_service(0, window, cx));
    wait_for(&a.join("up.txt"));
    settle(cx);
    let id = running_tasks(&h, cx)[0].id;
    let close: &'static str = Box::leak(format!("term-tab-close-{id}").into_boxed_str());

    h.click(close, cx);
    assert!(h.has("dialog-secondary", cx), "asks before closing");
    h.click("dialog-cancel", cx);
    assert_eq!(
        running_tasks(&h, cx).len(),
        1,
        "Keep Running leaves it alone"
    );
    assert!(!a.join("stopped.txt").exists());

    h.click(close, cx);
    h.click("dialog-secondary", cx);
    assert_eq!(wait_for(&a.join("stopped.txt")).trim(), "stopped");
    assert!(running_tasks(&h, cx).is_empty(), "the tab is gone");
}

#[cfg(unix)]
#[gpui_kit::test]
fn closing_the_folder_with_a_running_service_asks_then_stops_it(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.folder("ws");
    let a = spring_service(&h, "alpha", 8081);
    open_services(&h, 1, cx);
    h.with_app(cx, |app, window, cx| app.run_java_service(0, window, cx));
    wait_for(&a.join("up.txt"));
    settle(cx);

    h.with_app(cx, |app, window, cx| {
        app.request_switch(crate::app::Switch::Close, window, cx)
    });
    assert!(
        h.has("dialog-secondary", cx),
        "asks before closing the folder"
    );
    h.click("dialog-cancel", cx);
    assert!(
        cx.read(|cx| !h.app.read(cx).workspace.is_empty()),
        "still there"
    );
    assert_eq!(running_tasks(&h, cx).len(), 1);
    assert!(!a.join("stopped.txt").exists());

    h.with_app(cx, |app, window, cx| {
        app.request_switch(crate::app::Switch::Close, window, cx)
    });
    h.click("dialog-secondary", cx);
    assert!(
        cx.read(|cx| h.app.read(cx).workspace.is_empty()),
        "folder closed"
    );
    assert_eq!(wait_for(&a.join("stopped.txt")).trim(), "stopped");
}

#[cfg(unix)]
#[gpui_kit::test]
fn switching_folders_with_a_running_service_asks_first(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.folder("ws");
    let a = spring_service(&h, "alpha", 8081);
    let other = h.folder("other");
    open_services(&h, 1, cx);
    h.with_app(cx, |app, window, cx| app.run_java_service(0, window, cx));
    wait_for(&a.join("up.txt"));
    settle(cx);

    h.open_folder(&other, cx);
    assert!(h.has("dialog-secondary", cx), "open_folder asks too");
    h.click("dialog-secondary", cx);
    assert_eq!(wait_for(&a.join("stopped.txt")).trim(), "stopped");
}

#[cfg(unix)]
#[gpui_kit::test]
fn quitting_with_a_running_service_asks_first(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.folder("ws");
    let a = spring_service(&h, "alpha", 8081);
    open_services(&h, 1, cx);
    h.with_app(cx, |app, window, cx| app.run_java_service(0, window, cx));
    wait_for(&a.join("up.txt"));
    settle(cx);

    let allowed = h.with_app(cx, |app, window, cx| app.confirm_quit(window, cx));
    assert!(!allowed, "a running service blocks a silent quit");
    assert!(h.has("dialog-secondary", cx), "Quit Anyway / Keep Working");
    h.click("dialog-cancel", cx);
    // Quit stops running services (`quit` calls `terminate_all`).
    stop_everything(&h, cx);
    assert_eq!(wait_for(&a.join("stopped.txt")).trim(), "stopped");
}

#[cfg(unix)]
#[gpui_kit::test]
fn start_all_with_many_services_does_not_panic(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.folder("ws");
    let names = ["alpha", "beta", "gamma", "delta", "epsilon"];
    let mods: Vec<PathBuf> = names
        .iter()
        .enumerate()
        .map(|(i, n)| spring_service(&h, n, 8081 + i as u16))
        .collect();
    open_services(&h, 5, cx);
    h.click("sidebar-java", cx);
    h.click("java-start-all", cx);
    for m in &mods {
        wait_for(&m.join("up.txt"));
    }
    for _ in 0..30 {
        settle(cx);
        assert!(h.has("java-stop-all", cx));
    }
    assert_eq!(running_tasks(&h, cx).len(), 5);
    stop_everything(&h, cx);
}

/// Spring Boot modules with no wrapper: `mvn` comes from the JDK's `bin`
/// (the task command puts it first on `PATH`), so the tool probe path runs.
#[cfg(unix)]
#[gpui_kit::test]
fn start_all_without_wrappers_uses_the_tool_probe(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt;
    let h = Harness::new(cx);
    h.folder("ws");
    let names = ["alpha", "beta", "gamma", "delta", "epsilon"];
    let mods: Vec<PathBuf> = names
        .iter()
        .map(|n| {
            let m = spring_service(&h, n, 8081);
            std::fs::remove_file(m.join("mvnw")).unwrap();
            m
        })
        .collect();
    let jdk = fake_jdk(&h, "jdk21", "21.0.2");
    let mvn = jdk.join("bin/mvn");
    std::fs::write(
        &mvn,
        "#!/bin/sh\ntrap 'echo stopped > stopped.txt; exit 0' INT TERM\necho 'Tomcat started on port 8080 (http)'\necho up > up.txt\nwhile true; do sleep 0.1; done\n",
    )
    .unwrap();
    std::fs::set_permissions(&mvn, std::fs::Permissions::from_mode(0o755)).unwrap();
    let ws = h.dir.path().join("ws");
    h.open_folder(&ws, cx);
    h.with_app(cx, |app, window, cx| app.register_jdk(&jdk, window, cx));
    for _ in 0..100 {
        if cx.read(|cx| h.app.read(cx).java_services.len()) == 5 {
            break;
        }
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    h.click("sidebar-java", cx);
    h.click("java-start-all", cx);
    for m in &mods {
        wait_for(&m.join("up.txt"));
    }
    settle(cx);
    assert_eq!(running_tasks(&h, cx).len(), 5);
    stop_everything(&h, cx);
}

#[gpui_kit::test]
fn a_project_that_uses_lombok_is_noticed_and_the_download_is_offered(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let plain = h.folder("plain");
    std::fs::write(plain.join("pom.xml"), "<project/>").unwrap();
    h.open_folder(&plain, cx);
    assert!(!cx.read(|cx| h.app.read(cx).java_lombok));

    let lombok = h.folder("lombok-app");
    std::fs::write(
        lombok.join("pom.xml"),
        "<dependency><artifactId>lombok</artifactId></dependency>",
    )
    .unwrap();
    h.open_folder(&lombok, cx);
    assert!(
        cx.read(|cx| h.app.read(cx).java_lombok),
        "pom mentions Lombok"
    );

    h.with_app(cx, |app, window, cx| app.offer_lombok_download(window, cx));
    assert!(h.has("dialog-primary", cx), "Download");
    assert!(h.has("dialog-secondary", cx), "Not now");
}

#[gpui_kit::test]
fn the_status_bar_shows_jdtls_import_progress_until_it_is_ready(cx: &mut TestAppContext) {
    use crate::lsp::LspEvent;
    let h = Harness::new(cx);
    let plain = h.folder("plain");
    h.open_folder(&plain, cx);
    let status = |kind: &str, message: &str| LspEvent::Status {
        server: "jdtls".into(),
        kind: kind.into(),
        message: message.into(),
    };
    h.with_app(cx, |app, _, cx| {
        app.handle_lsp_event(
            status("Starting", "10% Starting Java Language Server - X"),
            cx,
        )
    });
    assert!(!h.has("status-java-server", cx), "not a Java project");

    let proj = h.folder("proj");
    std::fs::write(proj.join("pom.xml"), "<project/>").unwrap();
    h.open_folder(&proj, cx);
    assert!(
        !h.has("status-java-server", cx),
        "nothing reported for this server yet"
    );

    h.with_app(cx, |app, _, cx| {
        app.handle_lsp_event(
            status(
                "Starting",
                "24% Starting Java Language Server - Importing project common",
            ),
            cx,
        )
    });
    assert!(
        h.has("status-java-server", cx),
        "spinner + step while importing"
    );

    h.with_app(cx, |app, _, cx| {
        app.handle_lsp_event(status("ProjectStatus", "OK"), cx);
        app.handle_lsp_event(status("ServiceReady", "ServiceReady"), cx)
    });
    assert!(
        !h.has("status-java-server", cx),
        "ready: the indicator goes away"
    );

    h.with_app(cx, |app, _, cx| {
        app.handle_lsp_event(status("Error", "Out of memory"), cx)
    });
    assert!(h.has("status-java-server", cx), "an error stays visible");
}

#[gpui_kit::test]
fn reload_project_rereads_the_build_files(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let proj = h.folder("proj");
    let pom = proj.join("pom.xml");
    std::fs::write(&pom, "<project/>").unwrap();
    h.open_folder(&proj, cx);
    assert!(!cx.read(|cx| h.app.read(cx).java_lombok));

    // A pom edited behind the editor's back (git pull, a generator).
    std::fs::write(
        &pom,
        "<dependency><artifactId>lombok</artifactId></dependency>",
    )
    .unwrap();
    h.click("sidebar-java", cx);
    assert!(
        h.has("java-reload-maven", cx),
        "Reload project is in the Maven section"
    );
    h.click("java-reload-maven", cx);
    assert!(
        cx.read(|cx| h.app.read(cx).java_lombok),
        "the build files were read again (no language server is running: only a warning)"
    );
    assert!(h.has("java-reload-maven", cx), "the panel stays");
}

#[gpui_kit::test]
fn a_changed_pom_reaches_the_run_menus_and_the_lombok_check(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let proj = h.folder("proj");
    let pom = proj.join("pom.xml");
    std::fs::write(&pom, "<project/>").unwrap();
    h.open_folder(&proj, cx);
    std::fs::write(
        &pom,
        "<dependency><artifactId>lombok</artifactId></dependency>",
    )
    .unwrap();
    h.with_app(cx, |app, window, cx| {
        let change = crate::watch::FsChange {
            path: pom.clone(),
            structural: false,
        };
        app.java_files_changed(&[change], window, cx);
    });
    assert!(cx.read(|cx| h.app.read(cx).java_lombok));

    // Not a Java file: nothing happens (and nothing panics).
    h.with_app(cx, |app, window, cx| {
        let change = crate::watch::FsChange {
            path: proj.join("README.md"),
            structural: true,
        };
        app.java_files_changed(&[change], window, cx);
    });
}

#[gpui_kit::test]
fn a_failed_java_server_offers_a_restart_in_the_status_bar(cx: &mut TestAppContext) {
    use crate::lsp::LspEvent;
    let h = Harness::new(cx);
    let proj = h.folder("proj");
    std::fs::write(proj.join("pom.xml"), "<project/>").unwrap();
    h.open_folder(&proj, cx);
    h.with_app(cx, |app, _, cx| {
        app.handle_lsp_event(
            LspEvent::Status {
                server: "jdtls".into(),
                kind: "Error".into(),
                message: "Language server stopped".into(),
            },
            cx,
        )
    });
    assert!(h.has("status-java-server", cx), "the failure is visible");
    h.click("status-java-server", cx);
    assert!(
        !h.has("status-java-server", cx),
        "Restart starts from a clean slate (the old failure is gone)"
    );
}

#[gpui_kit::test]
fn clean_index_asks_then_wipes_the_workspace_index(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let proj = h.folder("proj");
    std::fs::write(proj.join("pom.xml"), "<project/>").unwrap();
    h.open_folder(&proj, cx);
    let index = crate::lsp::java_data_dir(&proj);
    std::fs::create_dir_all(index.join(".metadata")).unwrap();
    std::fs::write(index.join(".metadata/.lock"), "x").unwrap();

    h.click("sidebar-java", cx);
    h.click("java-clean-maven", cx);
    assert!(h.has("dialog-secondary", cx), "asks first");
    h.click("dialog-primary", cx);
    assert!(index.exists(), "Keep leaves the index alone");

    h.click("sidebar-java", cx);
    h.click("java-clean-maven", cx);
    h.click("dialog-secondary", cx);
    for _ in 0..100 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(10));
        cx.run_until_parked();
        if !index.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(!index.exists(), "the index is gone");
    let _ = std::fs::remove_dir_all(index);
}

#[gpui_kit::test]
fn library_sources_open_read_only_and_never_reach_the_language_server(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let proj = h.folder("proj");
    h.open_folder(&proj, cx);
    // Where jdtls library sources are kept (unique name, removed afterwards).
    let dir = dirs::cache_dir()
        .unwrap()
        .join("isengard/jdt-sources/isengard-test.jar/pkg");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Lib.java");
    std::fs::write(&path, "package pkg;\npublic class Lib {}\n").unwrap();
    assert!(crate::lsp::is_library_source(&path));

    h.with_app(cx, |app, window, cx| {
        app.lsp_open_location(&path, lsp_types::Range::default(), window, cx)
    });
    let before = h.tab(&path, cx).unwrap().1;
    h.input("typed", cx);
    assert_eq!(h.tab(&path, cx).unwrap().1, before, "read-only");
    assert!(
        !cx.read(|cx| h.app.read(cx).lsp.is_attached(&path)),
        "not sent to the language server"
    );
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

#[gpui_kit::test]
fn add_jdk_rejects_non_jdk_folder(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let empty = h.folder("not-a-jdk");
    h.with_app(cx, |app, window, cx| app.register_jdk(&empty, window, cx));
    assert!(cx.read(|cx| h.app.read(cx).java_home.is_none()));
}

#[gpui_kit::test]
fn missing_jdk_dialog_offers_download_add_and_rescan(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.with_app(cx, |app, window, cx| app.show_jdk_missing(window, cx));
    assert!(h.has("jdk-download", cx));
    assert!(h.has("jdk-add-existing", cx));
    assert!(h.has("jdk-rescan-dialog", cx));
}

#[gpui_kit::test]
fn commit_suggest_runs_in_parallel_across_repos(cx: &mut TestAppContext) {
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::new(cx);
    let folder = h.folder("proj");
    h.open_folder(&folder, cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);

    let (first, second, same_again, ready_after) = cx.update(|cx| {
        let panel = h.app.read(cx).agent.clone().unwrap();
        panel.update(cx, |panel, cx| {
            let a = panel.request_commit_message("/repo-a".into(), "a".into(), cx);
            let ready = panel.can_suggest_commit();
            let b = panel.request_commit_message("/repo-b".into(), "b".into(), cx);
            let dup = panel.request_commit_message("/repo-a".into(), "a".into(), cx);
            (a, b, dup, ready)
        })
    });
    assert!(first, "first repo starts");
    assert!(ready_after, "Suggest stays available in other repos");
    assert!(second, "second repo starts while the first is running");
    assert!(!same_again, "the same repo cannot double-start");
}

#[gpui_kit::test]
fn git_suggest_menu_lists_generate_and_agents(cx: &mut TestAppContext) {
    // One PencilSparkles control: Generate (heuristic) + Claude.
    let h = Harness::new(cx);
    let folder = h.folder("proj");
    h.open_folder(&folder, cx);
    // Don't call on_show_git (async refresh would wipe the seeded section).
    h.with_app(cx, |app, window, cx| {
        app.sidebar_view = super::SidebarView::Git;
        app.sidebar_visible = true;
        let root = folder.clone();
        app.git.update(cx, |git, cx| {
            git.seed_suggest_repo_for_test(root, &["src/a.rs"], window, cx);
        });
        cx.notify();
    });
    cx.run_until_parked();
    assert!(h.has("git-suggest-0", cx), "single Suggest trigger");
    assert!(!h.has("git-suggest-ai-0", cx), "no separate AI button");
    h.click("git-suggest-0", cx);
    assert!(h.has("git-suggest-generate-0", cx), "Generate in menu");
    assert!(h.has("git-suggest-ai-claude-0", cx), "Claude in menu");
    h.click("git-suggest-generate-0", cx);
    let msg = cx.read(|cx| {
        h.app
            .read(cx)
            .git
            .read(cx)
            .commit_message_for_test(&folder, cx)
    });
    assert!(
        !msg.trim().is_empty(),
        "Generate fills the commit box: {msg:?}"
    );
}

#[gpui_kit::test]
fn git_suggest_ai_runs_for_ready_claude_slot(cx: &mut TestAppContext) {
    // Built-in Claude slot + FakeAgent: menu → Claude starts a silent job.
    let agent = FakeAgent::new();
    crate::acp::testing::install(&agent);
    let h = Harness::with_config(AppConfig::default(), cx);
    let folder = h.folder("proj");
    remember_workspace_agent(&h, &folder, "claude", cx);
    h.open_folder(&folder, cx);
    h.press("secondary-shift-b", cx);
    h.wait_ready(cx);

    let news_before = agent
        .calls()
        .iter()
        .filter(|c| c.starts_with("new "))
        .count();
    h.with_app(cx, |app, window, cx| {
        app.suggest_git_commit_ai(folder.clone(), vec!["a.rs".into()], window, cx);
    });
    h.wait_for(cx, "commit suggest opened a throwaway session", |_| {
        agent
            .calls()
            .iter()
            .filter(|c| c.starts_with("new "))
            .count()
            > news_before
    });
    assert!(
        cx.read(|cx| h.app.read(cx).pending_commit_suggest.is_none()),
        "no queue when Claude is already Ready"
    );
}

#[gpui_kit::test]
fn git_repo_sections_collapse_independently(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let a = PathBuf::from("/repo-a");
    let b = PathBuf::from("/repo-b");
    let (a_collapsed, b_collapsed, a_again) = cx.update(|cx| {
        let git = h.app.read(cx).git.clone();
        git.update(cx, |git, cx| {
            git.toggle_repo(&a, cx);
            let first = (git.is_repo_collapsed(&a), git.is_repo_collapsed(&b));
            git.toggle_repo(&a, cx);
            (first.0, first.1, git.is_repo_collapsed(&a))
        })
    });
    assert!(a_collapsed, "toggled repo folds");
    assert!(!b_collapsed, "other repo is untouched");
    assert!(!a_again, "second toggle expands again");
}

#[gpui_kit::test]
fn git_repo_header_shows_label_and_branch(cx: &mut TestAppContext) {
    // Header keeps repo label + long branch (layout: branch truncates first).
    let h = Harness::new(cx);
    let folder = h.folder("craftbox");
    h.open_folder(&folder, cx);
    h.with_app(cx, |app, window, cx| {
        app.sidebar_view = super::SidebarView::Git;
        app.sidebar_visible = true;
        let root = folder.clone();
        app.git.update(cx, |git, cx| {
            git.seed_repo_for_test(
                root,
                "craftbox",
                "feature/screen-capture-multiple-source",
                &["src/a.rs"],
                window,
                cx,
            );
        });
        cx.notify();
    });
    cx.run_until_parked();
    // Suggest trigger proves the section chrome painted (header is non-Button).
    assert!(h.has("git-suggest-0", cx), "section chrome is painted");
    let sections = cx.read(|cx| h.app.read(cx).git.read(cx).sections_for_test());
    assert_eq!(
        sections,
        vec![(
            "craftbox".into(),
            "feature/screen-capture-multiple-source".into()
        )],
        "header keeps full repo label + long branch (branch truncates in layout)"
    );
}

fn fake_release(version: &str) -> crate::update::Release {
    crate::update::Release {
        tag: format!("v{version}"),
        version: version.into(),
        notes: "- something new".into(),
        page_url: "https://example.invalid/release".into(),
        assets: Vec::new(),
    }
}

#[gpui_kit::test]
fn update_dialog_skip_remembers_version(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.with_app(cx, |app, window, cx| {
        app.show_update_available(
            fake_release("9.9.9"),
            crate::update::InstallKind::Manual,
            false,
            window,
            cx,
        );
    });
    assert!(h.has("update-primary", cx), "availability dialog is open");
    h.click("update-skip", cx);
    assert!(!h.has("update-primary", cx), "dialog closes");
    let skipped = cx.read(|cx| h.app.read(cx).config.updates.skipped_version.clone());
    assert_eq!(skipped.as_deref(), Some("9.9.9"));
}

#[gpui_kit::test]
fn update_dialog_later_closes_without_skipping(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.with_app(cx, |app, window, cx| {
        app.show_update_available(
            fake_release("9.9.9"),
            crate::update::InstallKind::Manual,
            false,
            window,
            cx,
        );
    });
    h.click("update-later", cx);
    assert!(!h.has("update-primary", cx));
    let skipped = cx.read(|cx| h.app.read(cx).config.updates.skipped_version.clone());
    assert_eq!(skipped, None);
}

#[gpui_kit::test]
fn update_dialog_offers_mac_app_update(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let mut release = fake_release("9.9.9");
    release.assets.push(crate::update::Asset {
        name: "isengard-9.9.9-macos-universal.tar.gz".into(),
        url: "https://example.invalid/a.tar.gz".into(),
    });
    h.with_app(cx, |app, window, cx| {
        app.show_update_available(
            release,
            crate::update::InstallKind::MacApp {
                bundle: "/Applications/Isengard.app".into(),
            },
            true,
            window,
            cx,
        );
    });
    assert!(
        h.has("update-primary", cx),
        "macOS app copies get an update prompt"
    );
    h.click("update-later", cx);
    assert!(!h.has("update-primary", cx));
}

#[gpui_kit::test]
fn update_dialog_offers_windows_exe_update(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let mut release = fake_release("9.9.9");
    release.assets.push(crate::update::Asset {
        name: "isengard-9.9.9-windows-x86_64.zip".into(),
        url: "https://example.invalid/a.zip".into(),
    });
    h.with_app(cx, |app, window, cx| {
        app.show_update_available(
            release,
            crate::update::InstallKind::WinExe {
                exe: "C:/Isengard/isengard.exe".into(),
            },
            true,
            window,
            cx,
        );
    });
    assert!(
        h.has("update-primary", cx),
        "Windows installs get an update prompt"
    );
    h.click("update-later", cx);
    assert!(!h.has("update-primary", cx));
}

#[gpui_kit::test]
fn update_check_result_decides_whether_to_prompt(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    // Same version: silent on startup checks, no dialog, check time recorded.
    h.with_app(cx, |app, window, cx| {
        app.finish_update_check(
            Ok(fake_release(crate::update::current_version())),
            false,
            window,
            cx,
        );
    });
    assert!(!h.has("update-primary", cx));
    assert!(cx.read(|cx| h.app.read(cx).config.updates.last_check.is_some()));

    // A skipped version stays quiet unless the user asked.
    h.with_app(cx, |app, window, cx| {
        app.config.updates.skipped_version = Some("9.9.9".into());
        app.finish_update_check(Ok(fake_release("9.9.9")), false, window, cx);
    });
    assert!(
        !h.has("update-primary", cx),
        "skipped version is not offered"
    );

    // A newer, unskipped version prompts.
    h.with_app(cx, |app, window, cx| {
        app.finish_update_check(Ok(fake_release("9.9.10")), false, window, cx);
    });
    assert!(h.has("update-primary", cx));
}

#[gpui_kit::test]
fn update_restart_dialog_goes_through_unsaved_prompt(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let root = h.dir.path().to_path_buf();
    h.open_folder(&root, cx);
    let file = h.file("a.txt", "a");
    h.open(&file, cx);
    h.input("!", cx);

    h.with_app(cx, |app, window, cx| {
        app.show_update_restart(PathBuf::from("/nonexistent/isengard"), window, cx);
    });
    assert!(h.has("update-restart", cx));
    h.click("update-restart", cx);
    // Dirty tab: the quit prompt appears and the app is still running.
    assert!(h.has("dialog-secondary", cx), "unsaved-changes prompt");
    assert!(cx.read(|cx| h.app.read(cx).relaunch_exe.is_some()));
}

#[gpui_kit::test]
fn update_install_command_dialog_copies_and_types(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let root = h.dir.path().to_path_buf();
    h.open_folder(&root, cx);
    let package = PathBuf::from("/tmp/isengard-9.9.9-1.x86_64.rpm");
    let expected = crate::update::install_command("dnf", &package);

    h.with_app(cx, |app, window, cx| {
        app.show_update_install_command(package.clone(), "dnf", window, cx);
    });
    assert!(h.has("update-terminal", cx));
    h.click("update-copy", cx);
    let copied = cx.read(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some(expected.as_str()));
    assert!(!h.has("update-terminal", cx), "dialog closes after copy");

    h.with_app(cx, |app, window, cx| {
        app.show_update_install_command(package.clone(), "dnf", window, cx);
    });
    h.click("update-terminal", cx);
    assert!(
        cx.read(|cx| h.app.read(cx).terminal.read(cx).has_sessions()),
        "terminal tab opened with the command typed"
    );
}

#[gpui_kit::test]
fn update_install_now_asks_for_the_password(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let package = PathBuf::from("/tmp/isengard-9.9.9-1.x86_64.rpm");
    h.with_app(cx, |app, window, cx| {
        app.show_update_install_command(package.clone(), "dnf", window, cx);
    });
    h.click("update-install", cx);
    assert!(h.has("update-password-ok", cx), "password dialog opens");
    assert!(!h.has("update-install", cx));
    h.click("update-password-cancel", cx);
    assert!(!h.has("update-password-ok", cx));
}

#[gpui_kit::test]
fn update_password_enter_starts_the_install(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let package = PathBuf::from("/tmp/isengard-9.9.9-1.x86_64.rpm");
    h.with_app(cx, |app, window, cx| {
        app.show_update_password(package.clone(), "dnf", None, window, cx);
    });
    assert!(h.has("update-password-ok", cx), "password dialog opens");
    // Busy, so the install itself is a no-op: this must not run sudo.
    h.with_app(cx, |app, _, _| app.update_busy = true);
    h.input("hunter2", cx);
    h.press("enter", cx);
    assert!(!h.has("update-password-ok", cx), "dialog closes on Enter");
}

#[gpui_kit::test]
fn check_for_updates_menu_action_reaches_the_handler(cx: &mut TestAppContext) {
    use gpui_kit::Action as _;
    let h = Harness::new(cx);
    *crate::update::TEST_LATEST.lock().unwrap() = Some(fake_release("9.9.9"));
    // Same path as Isengard > Check for Updates…: a dispatched action.
    cx.update_window(h.window.into(), |_, window, cx| {
        window.dispatch_action(super::CheckForUpdates.boxed_clone(), cx);
    })
    .expect("window alive");
    h.wait_for(cx, "the update dialog", |cx| h.has("update-primary", cx));
    *crate::update::TEST_LATEST.lock().unwrap() = None;
}

#[gpui_kit::test]
fn agent_usage_bars_survive_rate_limiting(cx: &mut TestAppContext) {
    use crate::agent::limits::{FetchError, PlanLimits, Window};
    let h = Harness::new(cx);
    h.open_folder(h.dir.path(), cx);
    h.press("secondary-shift-b", cx);
    let panel = cx.read(|cx| h.app.read(cx).agent.clone()).unwrap();
    let state = |cx: &mut TestAppContext| cx.read(|cx| panel.read(cx).plan_limits_state_for_test());
    let limited = || FetchError {
        message: "usage request failed: 429".into(),
        rate_limited: true,
    };
    let week = |pct: f32| PlanLimits {
        session: None,
        week: Some(Window {
            percent: pct,
            resets_at: None,
        }),
        week_opus: None,
        week_sonnet: None,
        breakdown: Vec::new(),
        subscription: None,
    };

    // Fresh start while rate limited: nothing to show, but we know why.
    panel.update(cx, |p, cx| {
        p.apply_limits_fetch_for_test(Err(limited()), cx)
    });
    assert_eq!(state(cx), (false, false, true));

    // Numbers arrive.
    panel.update(cx, |p, cx| {
        p.apply_limits_fetch_for_test(Ok(week(25.0)), cx)
    });
    assert_eq!(state(cx), (true, false, false));

    // Rate limited again: the bar stays, dimmed.
    panel.update(cx, |p, cx| {
        p.apply_limits_fetch_for_test(Err(limited()), cx)
    });
    assert_eq!(state(cx), (true, true, true));

    // An empty 200 is not a recovery.
    panel.update(cx, |p, cx| {
        p.apply_limits_fetch_for_test(Ok(week(25.0)), cx)
    });
    assert_eq!(state(cx), (true, false, false));
    panel.update(cx, |p, cx| {
        p.apply_limits_fetch_for_test(Err("boom".to_string().into()), cx)
    });
    assert_eq!(state(cx), (true, true, false));
    panel.update(cx, |p, cx| {
        let empty = PlanLimits {
            week: None,
            ..week(0.0)
        };
        p.apply_limits_fetch_for_test(Ok(empty), cx);
    });
    assert_eq!(
        state(cx),
        (true, true, false),
        "empty payload keeps stale flag"
    );
}

#[gpui_kit::test]
fn agent_usage_refresh_button_does_not_toggle_the_strip(cx: &mut TestAppContext) {
    use crate::agent::limits::{PlanLimits, Window};
    let h = Harness::new(cx);
    h.open_folder(h.dir.path(), cx);
    h.press("secondary-shift-b", cx);
    let panel = cx.read(|cx| h.app.read(cx).agent.clone()).unwrap();
    panel.update(cx, |p, cx| {
        p.apply_limits_fetch_for_test(
            Ok(PlanLimits {
                session: None,
                week: Some(Window {
                    percent: 25.0,
                    resets_at: None,
                }),
                week_opus: None,
                week_sonnet: None,
                breakdown: Vec::new(),
                subscription: None,
            }),
            cx,
        )
    });
    assert!(h.has("agent-plan-usage-refresh", cx));
    h.click("agent-plan-usage-refresh", cx);
    assert!(
        !h.has("agent-plan-usage-detail", cx),
        "refresh click must not open the accordion"
    );
}

/// Kit's window `Root` binds Tab to focus traversal, which used to steal it
/// from the shell (no completion). The more specific `Terminal` context must
/// own it. (Pressing Tab for real would make the live shell answer off-thread,
/// which the test scheduler rejects, so assert on the keymap.)
#[gpui_kit::test]
fn tab_in_terminal_is_bound_to_the_shell(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let ctx = gpui_kit::KeyContext::parse("Terminal").expect("context");
    let keys = cx
        .update_window(h.window.into(), |_, window, _| {
            let first = |a: &dyn gpui_kit::Action| {
                window
                    .bindings_for_action_in_context(a, ctx.clone())
                    .last()
                    .map(|b| b.keystrokes()[0].unparse())
            };
            (
                first(&crate::terminal::view::SendTab),
                first(&crate::terminal::view::SendBackTab),
            )
        })
        .expect("window alive");
    assert_eq!(keys, (Some("tab".into()), Some("shift-tab".into())));
}

// --- Diff / conflict scroll sync ------------------------------------------

/// `lines` numbered lines; every `every`-th one differs per side so the panes
/// have hunks but different lengths.
fn numbered(lines: usize, tag: &str) -> String {
    (0..lines)
        .map(|i| {
            if i % 50 == 25 {
                format!("line {i} {tag}\n")
            } else {
                format!("line {i}\n")
            }
        })
        .collect()
}

impl Harness {
    /// Opens a Current|Incoming conflict compare (`conflict`) or a
    /// HEAD|Working Tree change diff of the two texts.
    fn open_diff_texts(&self, conflict: bool, left: &str, right: &str, cx: &mut TestAppContext) {
        let path = self.dir.path().join("c.txt");
        let (left, right) = (left.to_string(), right.to_string());
        self.with_app(cx, |app, window, cx| {
            let (virtual_path, kind) = if conflict {
                let n = crate::git::conflict_hunks(&left, &right).len();
                (
                    crate::editor::document::conflict_preview_path(&path),
                    super::tab::DiffKind::Conflict {
                        repo: self.dir.path().to_path_buf(),
                        rel_path: "c.txt".into(),
                        hunk_choices: vec![None; n],
                    },
                )
            } else {
                (
                    crate::editor::document::diff_preview_path(&path),
                    super::tab::DiffKind::Change { only: None },
                )
            };
            app.open_side_by_side_diff(
                virtual_path,
                crate::editor::language::Language::from_path(&path),
                kind,
                left,
                right,
                false,
                window,
                cx,
            );
        });
        cx.update_window(self.window.into(), |_, window, cx| window.render_frame(cx))
            .expect("window alive");
        cx.run_until_parked();
    }

    /// (left, right) editor states of the active diff tab.
    fn diff_panes(
        &self,
        cx: &mut TestAppContext,
    ) -> (
        Entity<gpui_kit::component::input::EditorState>,
        Entity<gpui_kit::component::input::EditorState>,
    ) {
        cx.read(
            |cx| match &self.app.read(cx).tabs.active().expect("tab").body {
                super::tab::TabBody::Diff { old, new, .. } => (old.clone(), new.clone()),
                _ => panic!("active tab is not a diff"),
            },
        )
    }

    fn mouse_move(&self, at: gpui_kit::Point<gpui_kit::Pixels>, cx: &mut TestAppContext) {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.dispatch_event(
                gpui_kit::MouseMoveEvent {
                    position: at,
                    pressed_button: None,
                    modifiers: Default::default(),
                }
                .to_platform_input(),
                cx,
            );
        })
        .expect("window alive");
        cx.run_until_parked();
    }

    fn wheel(&self, at: gpui_kit::Point<gpui_kit::Pixels>, dy: f32, cx: &mut TestAppContext) {
        self.wheel_xy(at, 0., dy, cx);
    }

    fn wheel_xy(
        &self,
        at: gpui_kit::Point<gpui_kit::Pixels>,
        dx: f32,
        dy: f32,
        cx: &mut TestAppContext,
    ) {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.dispatch_event(
                gpui_kit::ScrollWheelEvent {
                    position: at,
                    delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(dx), px(dy))),
                    ..Default::default()
                }
                .to_platform_input(),
                cx,
            );
            // Real frames run `on_next_frame` callbacks first, then paint.
            window.simulate_next_frame(cx);
            window.render_frame(cx);
        })
        .expect("window alive");
        cx.run_until_parked();
    }

    fn render_frames(&self, n: usize, cx: &mut TestAppContext) {
        for _ in 0..n {
            cx.update_window(self.window.into(), |_, window, cx| {
                window.simulate_next_frame(cx);
                window.render_frame(cx);
            })
            .expect("window alive");
            cx.run_until_parked();
        }
    }
}

/// Wheel `steps` ticks over the pane at `at` and assert the two panes never
/// disagree and the scroll never moves back the way it came (no snap to the
/// top, no jitter on the shorter pane).
fn assert_locked_scroll(
    h: &Harness,
    label: &str,
    at: gpui_kit::Point<gpui_kit::Pixels>,
    dy: f32,
    steps: usize,
    cx: &mut TestAppContext,
) {
    let (l, r) = h.diff_panes(cx);
    h.mouse_move(at, cx);
    let mut prev = cx.read(|cx| f32::from(l.read(cx).scroll_offset().y));
    for step in 0..steps {
        h.wheel(at, dy, cx);
        let (lo, ro) = cx.read(|cx| {
            (
                f32::from(l.read(cx).scroll_offset().y),
                f32::from(r.read(cx).scroll_offset().y),
            )
        });
        assert_eq!(lo, ro, "{label}: panes disagree at step {step}");
        assert!(
            (dy < 0. && lo <= prev) || (dy > 0. && lo >= prev),
            "{label}: scroll moved back at step {step} ({prev} -> {lo})"
        );
        prev = lo;
    }
}

/// The shorter pane used to be pushed offsets past its own end on every
/// scroll tick, so it painted over-scrolled frames and jittered.
#[gpui_kit::test]
fn diff_panes_stay_locked_when_one_is_shorter(cx: &mut TestAppContext) {
    for (conflict, left_lines, right_lines) in [
        (true, 150, 400),
        (true, 400, 150),
        // A pane that fits in the viewport (max offset 0) must not pin
        // the longer one to the top.
        (true, 10, 400),
        (false, 10, 400),
    ] {
        let label = format!(
            "{} {left_lines}|{right_lines}",
            if conflict { "conflict" } else { "change" }
        );
        let h = Harness::new(cx);
        h.open_diff_texts(
            conflict,
            &numbered(left_lines, "ours"),
            &numbered(right_lines, "theirs"),
            cx,
        );
        h.render_frames(3, cx);
        let (l, r) = h.diff_panes(cx);
        let (lb, rb) = cx.read(|cx| (l.read(cx).input_bounds(), r.read(cx).input_bounds()));
        // Scroll all the way down then back up over each pane in turn, well
        // past the shorter pane's last line.
        for (side, bounds) in [("left", lb), ("right", rb)] {
            let label = format!("{label}, over {side}");
            assert_locked_scroll(&h, &label, bounds.center(), -360., 24, cx);
            assert_locked_scroll(&h, &label, bounds.center(), 360., 24, cx);
            let top = cx.read(|cx| f32::from(l.read(cx).scroll_offset().y));
            assert_eq!(top, 0., "{label}: did not return to the top");
        }
    }
}

/// Opening / refreshing a diff in place re-equalises the panes.
#[gpui_kit::test]
fn reopened_diff_keeps_panes_locked(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.open_diff_texts(true, &numbered(400, "a"), &numbered(400, "b"), cx);
    // Same tab, now with a much shorter left side (the in-place refresh path).
    h.open_diff_texts(true, &numbered(100, "a"), &numbered(400, "b"), cx);
    h.render_frames(3, cx);
    let (_, r) = h.diff_panes(cx);
    let rb = cx.read(|cx| r.read(cx).input_bounds());
    assert_locked_scroll(&h, "reopened", rb.center(), -360., 24, cx);
}

/// The real thing: the editor window, a real jdtls, a real project. Ignored
/// (needs jdtls installed, a JDK 21+, a Maven project; ~30 s):
/// `cargo test -- --ignored --nocapture go_to_definition_with_real_jdtls`
#[cfg(unix)]
#[gpui_kit::test]
#[ignore]
fn go_to_definition_with_real_jdtls(cx: &mut TestAppContext) {
    use gpui_kit::component::input::GoToDefinition;
    let project = std::env::var_os("ISENGARD_JAVA_PROJECT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dirs::home_dir()
                .unwrap()
                .join("hell/extreme-jobs/java-learning/e-commerce-system")
        });
    if !project.join("pom.xml").is_file() {
        eprintln!("skipping: no Maven project at {}", project.display());
        return;
    }
    let h = Harness::new(cx);
    let root = h.dir.path().join("proj");
    let status = std::process::Command::new("rsync")
        .args([
            "-a",
            "--exclude",
            "target",
            "--exclude",
            ".git",
            "--exclude",
            "node_modules",
        ])
        .arg(format!("{}/", project.display()))
        .arg(&root)
        .status()
        .expect("rsync");
    assert!(status.success());

    // A file that imports a class defined in another module.
    let import = regex::Regex::new(r"(?m)^import\s+(co\.istad[\w.]*\.(\w+));").unwrap();
    let files: Vec<PathBuf> = ignore::WalkBuilder::new(&root)
        .build()
        .flatten()
        .map(|e| e.into_path())
        .filter(|p| {
            p.extension().is_some_and(|e| e == "java") && !p.to_string_lossy().contains("/target/")
        })
        .collect();
    let module_of = |p: &Path| {
        p.ancestors()
            .skip(1)
            .find(|d| d.join("pom.xml").is_file())
            .map(Path::to_path_buf)
    };
    let mut sample = None;
    'find: for file in &files {
        let Ok(text) = std::fs::read_to_string(file) else {
            continue;
        };
        for cap in import.captures_iter(&text) {
            let name = cap[2].to_string();
            if let Some(target) = files
                .iter()
                .find(|p| p.file_stem().is_some_and(|s| s == name.as_str()))
                && module_of(target) != module_of(file)
            {
                let at = cap.get(2).unwrap().start();
                let line = text[..at].matches('\n').count();
                let col = at - text[..at].rfind('\n').map_or(0, |i| i + 1);
                sample = Some((file.clone(), line, col, target.clone()));
                break 'find;
            }
        }
    }
    let (file, line, col, target) = sample.expect("a cross-module import");
    eprintln!(
        "sample: {}:{}:{} → {}",
        file.display(),
        line + 1,
        col,
        target.display()
    );

    h.open_folder(&root, cx);
    let jdk = crate::jdk::scan(&[])
        .into_iter()
        .find(|j| j.major >= 21)
        .expect("a JDK 21+");
    h.with_app(cx, |app, window, cx| {
        app.register_jdk(&jdk.home, window, cx)
    });
    h.open(&file, cx);

    // Wait for jdtls to start and import.
    let started = std::time::Instant::now();
    loop {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(10));
        cx.run_until_parked();
        let state = cx.read(|cx| {
            h.app
                .read(cx)
                .lsp
                .progress("jdtls")
                .map(|p| (p.phase, p.short()))
        });
        if matches!(state, Some((crate::lsp::ProgressPhase::Ready, _))) {
            break;
        }
        assert!(
            started.elapsed().as_secs() < 180,
            "jdtls never became ready: {state:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    eprintln!("jdtls ready after {:.1}s", started.elapsed().as_secs_f32());

    // Cursor on the imported name, then the Go to Definition action.
    h.with_app(cx, |app, window, cx| {
        let state = app.tabs.active().unwrap().editor_state().unwrap().clone();
        state.update(cx, |s, cx| {
            s.set_cursor_position(
                gpui_kit::component::input::Position::new(line as u32, col as u32 + 1),
                window,
                cx,
            )
        });
        window.dispatch_action(Box::new(GoToDefinition), cx);
    });
    let asked = std::time::Instant::now();
    let mut landed = false;
    while asked.elapsed().as_secs() < 30 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(10));
        cx.run_until_parked();
        let active = cx.read(|cx| h.app.read(cx).tabs.active().map(|t| t.path.clone()));
        if active.as_deref() == Some(target.as_path()) {
            landed = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let active = cx.read(|cx| h.app.read(cx).tabs.active().map(|t| t.path.clone()));
    eprintln!(
        "after {:.1}s the active tab is {active:?}",
        asked.elapsed().as_secs_f32()
    );
    assert!(landed, "Go to Definition did not open {}", target.display());

    // A library type (`java.util.List`): jdtls hands out a `jdt://` source,
    // which opens as a read-only file under the library cache.
    let (lib_file, lib_line, lib_col) = files
        .iter()
        .find_map(|f| {
            let text = std::fs::read_to_string(f).ok()?;
            let at = text.find("import java.util.List;")? + "import java.util.".len();
            let line = text[..at].matches('\n').count();
            let col = at - text[..at].rfind('\n').map_or(0, |i| i + 1);
            Some((f.clone(), line, col))
        })
        .expect("a file importing java.util.List");
    h.open(&lib_file, cx);
    h.with_app(cx, |app, window, cx| {
        let state = app.tabs.active().unwrap().editor_state().unwrap().clone();
        state.update(cx, |s, cx| {
            s.set_cursor_position(
                gpui_kit::component::input::Position::new(lib_line as u32, lib_col as u32 + 1),
                window,
                cx,
            )
        });
        window.dispatch_action(Box::new(GoToDefinition), cx);
    });
    let mut library = None;
    let asked = std::time::Instant::now();
    while asked.elapsed().as_secs() < 30 {
        cx.executor()
            .advance_clock(std::time::Duration::from_millis(10));
        cx.run_until_parked();
        let active = cx.read(|cx| h.app.read(cx).tabs.active().map(|t| t.path.clone()));
        if active
            .as_ref()
            .is_some_and(|p| crate::lsp::is_library_source(p))
        {
            library = active;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let library = library.expect("Go to Definition on java.util.List opened its source");
    eprintln!(
        "library source opened after {:.1}s: {}",
        asked.elapsed().as_secs_f32(),
        library.display()
    );
    assert!(library.ends_with("java.util/List.java"));
    let before = h.tab(&library, cx).unwrap().1;
    assert!(before.contains("interface List"), "the JDK's own source");
    h.input("typed", cx);
    assert_eq!(
        h.tab(&library, cx).unwrap().1,
        before,
        "library sources are read-only"
    );
}

/// A missing icon only logs "could not find asset" at paint time, so check
/// every icon the env-variable UI uses is bundled.
#[test]
fn env_variable_icons_are_bundled() {
    use gpui_kit::AssetSource as _;
    for name in [
        "lock",
        "lock-open",
        "triangle-alert",
        "trash",
        "plus",
        "settings",
    ] {
        let path = format!("icons/{name}.svg");
        assert!(
            crate::AppAssets.load(&path).unwrap().is_some(),
            "missing asset {path}"
        );
    }
}

/// Timing baseline for opening and editing a very large file.
/// `cargo test -- --ignored --nocapture large_file_baseline`
/// `ISENGARD_LARGE_FILE=/path/to/pnpm-lock.yaml` uses a real file instead of
/// the generated 20k-line YAML.
#[gpui_kit::test]
#[ignore]
fn large_file_baseline(cx: &mut TestAppContext) {
    use std::time::Instant;

    let h = Harness::new(cx);
    let path = match std::env::var_os("ISENGARD_LARGE_FILE") {
        Some(p) => PathBuf::from(p),
        None => {
            let mut text = String::new();
            for i in 0..4000 {
                text.push_str(&format!(
                    "  /pkg-{i}@1.0.{i}:\n    resolution: {{integrity: sha512-abcdefghijklmnopqrstuvwxyz{i}}}\n    dependencies:\n      dep-a: 1.0.0\n      dep-b: 2.0.0\n"
                ));
            }
            h.file("big.yaml", &text)
        }
    };
    let lines = std::fs::read_to_string(&path).map_or(0, |t| t.lines().count());
    println!("file: {} ({lines} lines)", path.display());

    print_memory("before open");
    let t = Instant::now();
    h.open(&path, cx);
    finish_parse(cx);
    println!("open_file + settle: {:?}", t.elapsed());
    print_memory("opened");

    let t = Instant::now();
    for _ in 0..50 {
        h.press("down", cx);
    }
    println!("50 cursor moves: {:?}", t.elapsed());

    let t = Instant::now();
    for _ in 0..20 {
        h.input("x", cx);
    }
    println!("20 keystrokes: {:?}", t.elapsed());

    let t = Instant::now();
    h.press("secondary-end", cx);
    finish_parse(cx);
    println!("jump to end: {:?}", t.elapsed());
    print_memory("edited");

    h.with_app(cx, |app, window, cx| app.close_tab(&path, window, cx));
    finish_parse(cx);
    print_memory("closed");
}

/// Runs the highlighter's debounced background parse to completion.
fn finish_parse(cx: &mut TestAppContext) {
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(500));
    cx.run_until_parked();
}

/// This process's resident memory now and its peak (Linux only).
fn print_memory(when: &str) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let mb = |key: &str| {
        status
            .lines()
            .find_map(|l| l.strip_prefix(key))
            .and_then(|l| l.split_whitespace().next())
            .and_then(|kb| kb.parse::<u64>().ok())
            .map_or(0, |kb| kb / 1024)
    };
    println!("RSS {when}: {} MB (peak {} MB)", mb("VmRSS:"), mb("VmHWM:"));
}

#[cfg(unix)]
#[gpui_kit::test]
fn terminal_shell_dialog_saves_and_new_tabs_use_it(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let ws = h.folder("ws");
    h.open_folder(&ws, cx);
    // The header button is only drawn while the panel is open; open it first.
    h.with_app(cx, |app, window, cx| app.create_terminal(window, cx));
    h.click("terminal-shell", cx);
    assert!(h.has("terminal-shell-save", cx));
    assert!(h.has("terminal-shell-auto", cx));
    h.with_app(cx, |app, window, cx| {
        app.save_terminal_shell(Some("/no/such/shell".into()), window, cx);
        assert_eq!(app.config.terminal_shell, None, "missing shell refused");
        app.save_terminal_shell(Some("/bin/sh".into()), window, cx);
    });
    h.with_app(cx, |app, _, cx| {
        assert_eq!(app.config.terminal_shell.as_deref(), Some("/bin/sh"));
        assert_eq!(app.terminal.read(cx).shell(), Some("/bin/sh"));
    });
    h.with_app(cx, |app, window, cx| {
        app.save_terminal_shell(None, window, cx);
        assert_eq!(app.config.terminal_shell, None);
    });
}

#[gpui_kit::test]
fn footer_shows_ram_and_cpu_with_a_breakdown(cx: &mut TestAppContext) {
    use crate::resources::{Bucket, Row, Usage};
    let h = Harness::new(cx);
    let ws = h.folder("ws");
    h.open_folder(&ws, cx);
    h.with_app(cx, |app, window, cx| app.create_terminal(window, cx));
    let row = |bucket, mb: u64, cpu, top: Option<&str>| Row {
        bucket,
        mem: mb << 20,
        cpu,
        procs: 1,
        top: top.map(String::from),
        pids: Vec::new(),
    };
    h.with_app(cx, |app, _, cx| {
        app.set_usage(
            Usage {
                rows: vec![
                    row(Bucket::Editor, 300, 3., None),
                    row(Bucket::Server("jdtls".into()), 800, 1., None),
                    row(Bucket::Shell(1), 700, 9., Some("node (next)")),
                ],
            },
            cx,
        );
    });
    h.click("status-usage", cx);
    h.with_app(cx, |app, _, cx| {
        let lines: Vec<(String, String)> = app
            .usage_lines(cx)
            .into_iter()
            .map(|l| (l.label, l.mem))
            .collect();
        assert!(lines.contains(&("Isengard (UI)".into(), "300 MB".into())));
        assert!(lines.contains(&("  jdtls".into(), "800 MB".into())));
        let title = app.terminal.read(cx).tab_title(1).unwrap().to_string();
        assert!(lines.contains(&(format!("  {title} — node (next)"), "700 MB".into())));
        assert_eq!(
            lines.last().unwrap(),
            &("Total".to_string(), "1.8 GB".to_string())
        );
        let total = app.usage_lines(cx).pop().unwrap();
        assert_eq!(total.cpu, "13%");
    });

    // Running containers join the breakdown and the total, and stay there
    // when the next process sample (which knows nothing of them) arrives.
    h.with_app(cx, |app, _, cx| {
        app.set_container_usage(
            vec![crate::docker::Stat {
                name: "db".into(),
                mem: 200 << 20,
                cpu: 0.,
            }],
            cx,
        );
        app.set_usage(app.usage.clone(), cx);
        let lines: Vec<(String, String)> = app
            .usage_lines(cx)
            .into_iter()
            .map(|l| (l.label, l.mem))
            .collect();
        assert!(lines.contains(&("Containers".into(), String::new())));
        assert_eq!(lines.iter().filter(|(l, _)| l == "  db").count(), 1);
        assert!(lines.contains(&("  db".into(), "200 MB".into())));
        assert_eq!(lines.last().unwrap().1, "2.0 GB");
        app.set_container_usage(Vec::new(), cx);
        assert_eq!(app.usage_lines(cx).pop().unwrap().mem, "1.8 GB");
    });
}

/// A service whose `mvnw` leaves a child behind that ignores INT / TERM and
/// has its own session (no process-group kill reaches it): the port-holding
/// orphan. Perl does the `setsid`: macOS has no `setsid` command.
#[cfg(unix)]
fn service_with_orphan(h: &Harness, name: &str) -> PathBuf {
    let module = maven_project(
        h,
        &format!("ws/{name}"),
        "trap 'exit 0' INT TERM\n( trap '' INT TERM HUP; exec perl -MPOSIX -e 'POSIX::setsid(); exec @ARGV' sleep 300 ) </dev/null >/dev/null 2>&1 &\necho $! > child.pid\necho 'Tomcat started on port 8099 (http)'\necho up > up.txt\nwhile true; do sleep 0.1; done",
    );
    std::fs::write(
        module.join("pom.xml"),
        "<artifactId>spring-boot-starter</artifactId>",
    )
    .unwrap();
    std::fs::create_dir_all(module.join("src/main/java")).unwrap();
    std::fs::write(
        module.join("src/main/java/App.java"),
        format!(
            "@SpringBootApplication\nclass {name}App {{ public static void main(String[] a) {{}} }}"
        ),
    )
    .unwrap();
    module
}

/// Runs (a zombie is gone, as far as a port is concerned).
#[cfg(unix)]
fn process_running(pid: u32) -> bool {
    // `ps` rather than /proc: macOS has no /proc, so every pid read as dead.
    std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .ok()
        .and_then(|out| String::from_utf8_lossy(&out.stdout).trim().chars().next())
        .is_some_and(|state| state != 'Z')
}

#[cfg(unix)]
#[gpui_kit::test]
fn stop_waits_for_the_children_and_then_kills_them(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.folder("ws");
    let a = service_with_orphan(&h, "alpha");
    open_services(&h, 1, cx);
    h.with_app(cx, |app, window, cx| app.run_java_service(0, window, cx));
    wait_for(&a.join("up.txt"));
    let child: u32 = wait_for(&a.join("child.pid")).trim().parse().unwrap();
    wait_for_running(&h, 1, cx);
    assert!(process_running(child));
    let id = running_tasks(&h, cx)[0].id;

    h.with_app(cx, |app, _, cx| app.stop_java_task(id, cx));
    // The script exits at once, but its child still holds the "port": the
    // tab must stay (stopping) while it lives, not report a finished service.
    for _ in 0..5 {
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(
        process_running(child),
        "child is still alive before the grace period"
    );
    assert_eq!(running_tasks(&h, cx).len(), 1, "still counts as running");

    // After the grace period the tree is killed and the tab closes.
    for _ in 0..40 {
        cx.executor()
            .advance_clock(std::time::Duration::from_secs(1));
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(250));
        if running_tasks(&h, cx).is_empty() {
            break;
        }
    }
    assert!(running_tasks(&h, cx).is_empty(), "stopped after the kill");
    assert!(!process_running(child), "the orphan was killed");
}

#[cfg(unix)]
#[gpui_kit::test]
fn closing_the_tab_kills_what_the_service_left_behind(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.folder("ws");
    let a = service_with_orphan(&h, "alpha");
    open_services(&h, 1, cx);
    h.with_app(cx, |app, window, cx| app.run_java_service(0, window, cx));
    wait_for(&a.join("up.txt"));
    let child: u32 = wait_for(&a.join("child.pid")).trim().parse().unwrap();
    wait_for_running(&h, 1, cx);
    assert!(process_running(child), "the orphan started");
    let id = running_tasks(&h, cx)[0].id;
    // The RAM sampler notes the tree every 2 s (off in tests): do it by hand.
    h.with_app(cx, |app, _, cx| {
        let roots = app.terminal.read(cx).usage_roots();
        let usage = crate::resources::Sampler::new().sample(&roots);
        app.terminal
            .update(cx, |term, cx| term.set_usage(usage, cx));
    });
    h.with_app(cx, |app, window, cx| {
        app.terminal
            .update(cx, |term, cx| term.close_tab(id, window, cx));
    });
    for _ in 0..60 {
        if !process_running(child) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    assert!(!process_running(child), "closing the tab ended the orphan");
}

/// The edit jdtls sends for "Add constructor" inserts Eclipse-style tabs; the
/// editor must write its own indent (spaces, 2 by default).
#[gpui_kit::test]
fn a_generated_constructor_follows_the_editor_indent(cx: &mut TestAppContext) {
    use lsp_types::{Position, Range, TextEdit, WorkspaceEdit};
    let h = Harness::new(cx);
    let original = "package a;\n\npublic class P extends G {\n\n}\n";
    let path = h.file("P.java", original);
    h.open(&path, cx);
    let edit = WorkspaceEdit {
        changes: Some(
            [(
                crate::lsp::uri::path_to_uri(&path).unwrap(),
                vec![TextEdit {
                    range: Range::new(Position::new(2, 26), Position::new(2, 26)),
                    new_text: "\n\n\tpublic P(int status) {\n\t\tsuper(status);\n\t}".into(),
                }],
            )]
            .into(),
        ),
        ..Default::default()
    };
    h.with_app(cx, |app, window, cx| {
        app.apply_workspace_edit(edit, window, cx)
    });
    let text = h.with_app(cx, |app, _, cx| {
        let tab = app.tabs.iter().find(|t| t.path == path).expect("tab");
        tab.editor_state().unwrap().read(cx).value().to_string()
    });
    assert_eq!(
        text,
        "package a;\n\npublic class P extends G {\n\n  public P(int status) {\n    super(status);\n  }\n\n}\n"
    );
}

/// jdtls answers a format with several edits, all against the original text
/// (taken from a real run). Applied one after another in that order they cut
/// and shift the text; the buffer must end up as the server meant.
#[gpui_kit::test]
fn several_format_edits_land_on_the_original_text(cx: &mut TestAppContext) {
    use lsp_types::{Position, Range, TextEdit, WorkspaceEdit};
    let h = Harness::new(cx);
    let original = "package a;\n\npublic class P extends G {\n\n\tpublic P(int status, String message) {\n\t\tsuper(status, message);\n\t\t//TODO Auto-generated constructor stub\n\t}\n\n}\n";
    let path = h.file("P.java", original);
    h.open(&path, cx);
    let e = |sl, sc, el, ec, text: &str| TextEdit {
        range: Range::new(Position::new(sl, sc), Position::new(el, ec)),
        new_text: text.into(),
    };
    let edits = vec![
        e(2, 26, 4, 1, "\n\n  "),
        e(4, 39, 5, 2, "\n    "),
        e(5, 25, 6, 2, "\n    "),
        e(6, 4, 6, 4, " "),
        e(6, 40, 7, 1, "\n  "),
    ];
    let want = crate::lsp::apply_text_edits(original, &edits);
    let edit = WorkspaceEdit {
        changes: Some([(crate::lsp::uri::path_to_uri(&path).unwrap(), edits)].into()),
        ..Default::default()
    };
    h.with_app(cx, |app, window, cx| {
        app.apply_workspace_edit(edit, window, cx)
    });
    let text = h.with_app(cx, |app, _, cx| {
        let tab = app.tabs.iter().find(|t| t.path == path).expect("tab");
        tab.editor_state().unwrap().read(cx).value().to_string()
    });
    assert_eq!(text, want);
    assert!(
        text.contains(
            "  public P(int status, String message) {\n    super(status, message);\n    // TODO"
        ),
        "{text}"
    );
}

/// Wayland can't raise a window without a token, so when the tray click's token
/// did not get the editor up, a "Screenshot ready" notification follows (only
/// when Isengard is not the focused app). Linux only.
#[gpui_kit::test]
fn a_finished_screenshot_notifies_when_the_app_is_not_focused(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.open_folder(h.dir.path(), cx);
    let before = crate::notify::alerts_for_test();
    let linux = usize::from(cfg!(target_os = "linux"));
    // Headless, no window is ever focused (the focused case can't be set up here).
    cx.update(|cx| crate::app::screenshot_ready_alert(cx));
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(crate::notify::alerts_for_test(), before + linux);
}

#[gpui_kit::test]
fn screenshot_menu_sets_delay_and_editor_copies_an_image(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.open_folder(h.dir.path(), cx);
    if crate::screenshot::supported() {
        h.click("status-screenshot", cx);
        h.click("shot-delay-3", cx);
        assert_eq!(
            h.has("shot-region", cx),
            crate::screenshot::region_supported(),
            "Region row only where the OS provides the selection UI"
        );
        assert_eq!(h.with_app(cx, |app, _, _| app.screenshot.delay), 3);
    }

    let img = image::RgbaImage::from_pixel(40, 30, image::Rgba([10, 20, 30, 255]));
    h.with_app(cx, |app, window, cx| {
        app.open_screenshot_editor(img, window, cx)
    });
    assert!(
        h.has("shot-pen", cx) && h.has("shot-crop", cx),
        "editor toolbar"
    );
    cx.run_until_parked();
    let auto = cx.read(|cx| cx.read_from_clipboard());
    assert!(
        matches!(
            auto.as_ref().map(|i| i.entries()),
            Some([gpui_kit::ClipboardEntry::Image(_)])
        ),
        "capture lands on the clipboard by itself"
    );
    cx.update(|cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("x".into())));
    h.click("shot-copy", cx);

    let copied = cx.read(|cx| cx.read_from_clipboard());
    let item = copied.expect("clipboard written");
    assert!(
        matches!(item.entries(), [gpui_kit::ClipboardEntry::Image(_)]),
        "an image, not text"
    );
    assert!(!h.has("shot-copy", cx), "dialog closes after copy");
}

#[gpui_kit::test]
fn closing_the_window_removes_it_without_quitting_the_app(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    assert_eq!(cx.update(|cx| cx.windows().len()), 1);
    // What the title-bar close button does.
    h.with_app(cx, |app, window, cx| {
        if app.confirm_close(window, cx) {
            app.quit(cx);
        }
    });
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| cx.windows().len()), 0, "window is gone");
}

#[gpui_kit::test]
fn quit_from_the_menu_still_quits_after_a_cancelled_close(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    h.with_app(cx, |app, window, cx| {
        // A close whose dialog was cancelled leaves the flag set...
        assert!(app.confirm_close(window, cx));
        assert!(app.close_only);
        // ...and the next plain quit request clears it.
        assert!(app.confirm_quit(window, cx));
        assert!(!app.close_only);
    });
}

#[gpui_kit::test]
fn git_panel_selects_every_change_of_a_real_repo(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let folder = h.folder("proj");
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .args(args)
            .current_dir(&folder)
            .status()
            .expect("git runs")
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q"]);
    std::fs::write(folder.join("a.txt"), "a").unwrap();
    std::fs::write(folder.join("b.txt"), "b").unwrap();
    h.open_folder(&folder, cx);
    h.with_app(cx, |app, window, cx| {
        app.on_show_git(&super::ShowGit, window, cx)
    });
    h.wait_for(cx, "both changes listed", |cx| {
        h.app.read_with(cx, |app, cx| {
            app.git
                .read(cx)
                .selection_for_test()
                .is_some_and(|(n, _)| n == 2)
        })
    });
    let counts = cx.read(|cx| h.app.read(cx).git.read(cx).selection_for_test());
    assert_eq!(counts, Some((2, 2)), "all changes start selected");
}

#[gpui_kit::test]
fn theme_is_rounded_and_cards_are_rounder_than_controls(cx: &mut TestAppContext) {
    let _h = Harness::new(cx);
    let (radius, radius_lg) = cx.read(|cx| {
        use gpui_kit::component::ActiveTheme as _;
        (cx.theme().radius, cx.theme().radius_lg)
    });
    assert!(radius > gpui_kit::px(0.), "controls are rounded");
    assert!(
        radius_lg > radius,
        "dialogs / panel cards round more than controls"
    );
}

#[test]
fn title_bar_is_the_os_one_except_where_the_compositor_makes_us_draw_it() {
    use super::render::{TitleBarKind::*, title_bar_kind};
    assert_eq!(
        title_bar_kind(false, false),
        MenuRow,
        "Windows / Linux / X11"
    );
    assert_eq!(title_bar_kind(false, true), None, "macOS: system menu bar");
    assert_eq!(title_bar_kind(true, false), Drawn, "GNOME on Wayland");
}

/// Right-clicking inside the editor builds its context menu while the editor
/// state is still being updated, so the builder must not read that state.
#[gpui_kit::test]
fn right_clicking_the_editor_does_not_panic(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let java = h.file("A.java", "public class A {\n}\n");
    h.open(&java, cx);
    let input = cx.read(|cx| {
        let app = h.app.read(cx);
        let tab = app.tabs.iter().find(|t| t.path == java).unwrap();
        tab.editor_state().unwrap().entity_id().as_u64()
    });
    cx.update_window(h.window.into(), |_, window, cx| {
        window
            .within("isengard")
            .right_click(gpui_kit::ElementId::NamedInteger("input".into(), input), cx)
    })
    .expect("window alive");
    cx.run_until_parked();
    assert!(h.tab(&java, cx).is_some());
}

/// A new (or deleted) file has nothing to compare, so its diff opens one pane;
/// a modified file keeps both.
#[gpui_kit::test]
fn diff_of_an_added_file_shows_one_pane(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let file = h.file("new.txt", "fresh\n");
    let panes = |status: char, cx: &mut TestAppContext| -> (bool, bool) {
        let (file, dir) = (file.clone(), h.dir.path().to_path_buf());
        h.with_app(cx, |app, window, cx| {
            app.open_git_diff(
                dir,
                file.clone(),
                "new.txt".into(),
                status,
                None,
                false,
                window,
                cx,
            )
        });
        let ids = cx.read(|cx| {
            let app = h.app.read(cx);
            let tab = app.tabs.active().unwrap();
            match &tab.body {
                super::tab::TabBody::Diff { old, new, .. } => {
                    (old.entity_id().as_u64(), new.entity_id().as_u64())
                }
                _ => panic!("not a diff tab"),
            }
        });
        cx.update_window(h.window.into(), |_, window, cx| {
            window.render_frame(cx);
            let mut has = |id: u64| {
                window
                    .within("isengard")
                    .try_find(gpui_kit::ElementId::NamedInteger("input".into(), id))
                    .is_some()
            };
            (has(ids.0), has(ids.1))
        })
        .expect("window alive")
    };
    assert_eq!(panes('?', cx), (false, true), "untracked: new pane only");
    assert_eq!(panes('M', cx), (true, true), "modified: both panes");
}

/// The footer's tab size is saved per project: it re-sizes the open tabs, wins
/// over the configured size, and is what new Java files are generated with.
#[gpui_kit::test]
fn footer_tab_size_is_per_project(cx: &mut TestAppContext) {
    use crate::java_project::JavaKind;
    let h = Harness::new(cx);
    let root = h.dir.path().to_path_buf();
    let pkg = java_tree_fixture(&root);
    let a = pkg.join("A.java");
    std::fs::write(&a, "package com.acme;\n\npublic class A {\n}\n").unwrap();
    h.open_folder(&root, cx);
    h.open(&a, cx);
    let indent = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            h.app
                .read(cx)
                .tabs
                .iter()
                .find(|t| t.path == a)
                .and_then(|t| t.indent())
        })
        .map(|i| (i.tab_size, i.hard_tabs))
    };
    assert_eq!(indent(cx), Some((2, false)), "default is 2 spaces");

    h.with_app(cx, |app, window, cx| {
        app.create_java_type_in(&pkg, JavaKind::Exception, "Plain", window, cx)
            .unwrap()
    });
    let text = std::fs::read_to_string(pkg.join("Plain.java")).unwrap();
    assert!(
        text.contains("\n  public Plain(String message) {\n    super(message);"),
        "{text}"
    );

    h.click("status-indent", cx);
    h.click("indent-4", cx);
    assert_eq!(indent(cx), Some((4, false)));
    let saved = cx.read(|cx| h.app.read(cx).config.project_tab_sizes.clone());
    assert_eq!(saved.get(root.to_string_lossy().as_ref()), Some(&4));

    // New Java code follows the project's size; a reopened tab keeps it.
    h.with_app(cx, |app, window, cx| {
        app.create_java_type_in(&pkg, JavaKind::Exception, "Oops", window, cx)
            .unwrap()
    });
    let text = std::fs::read_to_string(pkg.join("Oops.java")).unwrap();
    assert!(
        text.contains("\n    public Oops(String message) {\n        super(message);"),
        "{text}"
    );
}

#[gpui_kit::test]
fn ssh_sidebar_click_shows_the_host_block_and_connect_button_opens_ssh(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let folder = h.folder("proj");
    h.open_folder(&folder, cx);
    let config = h.dir.path().join("ssh_config");
    let text = "Host first\n  HostName 1.1.1.1\n\nHost box\n  HostName 10.0.0.9\n  User me\n";
    std::fs::write(&config, text).unwrap();
    h.with_app(cx, |app, _, cx| {
        // Seeded from a temp file: `on_show_ssh` would read the real `~/.ssh/config`.
        app.ssh_hosts = crate::ssh_hosts::load_from(&config);
        app.sidebar_view = super::SidebarView::Ssh;
        app.sidebar_visible = true;
        cx.notify();
    });
    cx.run_until_parked();
    assert!(h.has("sidebar-ssh", cx), "SSH strip button");
    assert!(h.has("ssh-host-1", cx), "host row");
    assert!(h.has("ssh-connect-1", cx), "connect button");

    // Row click: shows the alias block in the editor, does not connect.
    h.click("ssh-host-1", cx);
    cx.run_until_parked();
    assert_eq!(
        h.terminal_session_count(cx),
        0,
        "row click must not connect"
    );
    let selected = h.with_app(cx, |app, _, cx| {
        let tab = app
            .tabs
            .iter()
            .find(|t| t.path == config)
            .expect("config tab");
        let state = tab.editor_state().expect("editor").clone();
        let state = state.read(cx);
        let range = state.selected_range();
        state.value().to_string()[range].to_string()
    });
    assert_eq!(selected, "Host box\n  HostName 10.0.0.9\n  User me");

    // Connect button: `ssh <alias>` in a terminal tab.
    h.click("ssh-connect-1", cx);
    cx.run_until_parked();
    assert!(h.terminal_visible(cx), "terminal opens");
    let title = cx.read(|cx| {
        h.app
            .read(cx)
            .terminal
            .read(cx)
            .active_title_for_test()
            .map(str::to_string)
    });
    assert_eq!(title.as_deref(), Some("ssh box"));
}

#[gpui_kit::test]
fn ssh_connect_with_arguments_prompts_remembers_and_prefills(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let folder = h.folder("proj");
    h.open_folder(&folder, cx);
    let config = h.dir.path().join("ssh_config");
    std::fs::write(
        &config,
        "Host first\n  HostName 1.1.1.1\n\nHost box\n  HostName 10.0.0.9\n",
    )
    .unwrap();
    h.with_app(cx, |app, _, cx| {
        app.ssh_hosts = crate::ssh_hosts::load_from(&config);
        app.sidebar_view = super::SidebarView::Ssh;
        app.sidebar_visible = true;
        cx.notify();
    });
    cx.run_until_parked();
    assert!(h.has("ssh-connect-args-1", cx), "args button");
    let title = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            h.app
                .read(cx)
                .terminal
                .read(cx)
                .active_title_for_test()
                .map(str::to_string)
        })
    };

    // Button opens the dialog; nothing connects until Connect.
    h.click("ssh-connect-args-1", cx);
    assert!(h.has("ssh-args-connect", cx), "dialog is open");
    assert_eq!(h.terminal_session_count(cx), 0, "opening must not connect");
    h.click("ssh-args-input", cx);
    h.input("-L 3308:localhost:3308", cx);
    h.click("ssh-args-connect", cx);
    assert!(!h.has("ssh-args-connect", cx), "Connect closes the dialog");
    assert_eq!(title(cx).as_deref(), Some("ssh -L 3308:localhost:3308 box"));
    let saved = h.with_app(cx, |app, _, _| app.config.ssh_args.get("box").cloned());
    assert_eq!(saved.as_deref(), Some("-L 3308:localhost:3308"));
    assert_eq!(
        std::fs::read_to_string(&config)
            .unwrap()
            .matches("LocalForward")
            .count(),
        0,
        "~/.ssh/config is untouched"
    );

    // The plain button stays a bare `ssh <alias>`.
    h.click("ssh-connect-1", cx);
    assert_eq!(title(cx).as_deref(), Some("ssh box"));

    // Reopening pre-fills the last arguments; Enter connects with them.
    h.click("ssh-connect-args-1", cx);
    h.click("ssh-args-input", cx);
    h.press("enter", cx);
    assert!(!h.has("ssh-args-connect", cx), "Enter closes the dialog");
    assert_eq!(title(cx).as_deref(), Some("ssh -L 3308:localhost:3308 box"));
}

#[gpui_kit::test]
fn accepting_an_auto_import_keeps_the_caret_after_the_inserted_name(cx: &mut TestAppContext) {
    use gpui_kit::component::input::EditorState;
    use gpui_kit::component::input::RopeExt as _;
    let h = Harness::new(cx);
    let text = "package p;\n\nclass A {\n  Lis\n}\n";
    let (caret, after) = h.with_app(cx, |_, window, cx| {
        let state = cx.new(|cx| EditorState::new(window, cx).default_value(text));
        state.update(cx, |state, cx| {
            let at = text.find("Lis").unwrap() + 3;
            let pos = state.text().offset_to_position(at);
            state.set_cursor_position(pos, window, cx);
            let item = lsp_types::CompletionItem {
                label: "List".into(),
                insert_text: Some("List".into()),
                additional_text_edits: Some(vec![lsp_types::TextEdit {
                    range: lsp_types::Range::new(
                        lsp_types::Position::new(1, 0),
                        lsp_types::Position::new(1, 0),
                    ),
                    new_text: "import java.util.List;\n".into(),
                }]),
                ..Default::default()
            };
            crate::lsp::bridge::accept_completion_with_imports(state, &item, window, cx);
            (state.cursor(), state.text().to_string())
        })
    });
    assert!(after.contains("import java.util.List;\n"), "{after}");
    let want = after.find("List\n}").unwrap() + 4;
    assert_eq!(caret, want, "caret must follow the typed name:\n{after}");
}

fn terminal_group(h: &Harness, cx: &mut TestAppContext) -> crate::terminal::panel::TabGroup {
    cx.read(|cx| h.app.read(cx).terminal.read(cx).group())
}

fn active_terminal(h: &Harness, cx: &mut TestAppContext) -> Option<usize> {
    cx.read(|cx| h.app.read(cx).terminal.read(cx).active_id_for_test())
}

fn has_terminal_row(h: &Harness, id: usize, cx: &mut TestAppContext) -> bool {
    h.has(
        Box::leak(format!("term-tab-close-{id}").into_boxed_str()),
        cx,
    )
}

#[gpui_kit::test]
fn terminal_offers_no_services_switch_outside_java(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let ws = h.folder("ws");
    h.open_folder(&ws, cx);
    h.with_app(cx, |app, w, cx| {
        app.on_toggle_terminal(&crate::app::ToggleTerminal, w, cx)
    });
    assert!(h.has("terminal-new", cx));
    assert!(!h.has("terminal-group-shells", cx));
    assert!(!h.has("terminal-group-services", cx));
}

#[cfg(unix)]
#[gpui_kit::test]
fn services_have_their_own_terminal_list(cx: &mut TestAppContext) {
    use crate::terminal::panel::TabGroup;
    let h = Harness::new(cx);
    h.folder("ws");
    // The build file is in a module, not at the workspace root.
    let a = spring_service(&h, "alpha", 8081);
    open_services(&h, 1, cx);
    h.with_app(cx, |app, w, cx| {
        app.on_toggle_terminal(&crate::app::ToggleTerminal, w, cx)
    });
    assert!(h.has("terminal-group-services", cx), "found by the scan");
    let shell = active_terminal(&h, cx).expect("shell");

    h.with_app(cx, |app, w, cx| app.run_java_service(0, w, cx));
    wait_for(&a.join("up.txt"));
    settle(cx);
    assert_eq!(terminal_group(&h, cx), TabGroup::Services);
    let service = active_terminal(&h, cx).expect("service");
    assert!(has_terminal_row(&h, service, cx));
    assert!(!has_terminal_row(&h, shell, cx));
    // A selected service does not change which shell is restored.
    assert_eq!(
        cx.read(|cx| h.app.read(cx).terminal.read(cx).active_index()),
        0
    );

    h.click("terminal-group-shells", cx);
    assert_eq!(active_terminal(&h, cx), Some(shell));
    assert!(has_terminal_row(&h, shell, cx));
    assert!(!has_terminal_row(&h, service, cx));

    // A restart leaves the user in the shell.
    h.with_app(cx, |app, _, cx| app.restart_java_task(service, cx));
    pump_until(cx, "the restart", |cx| {
        let tasks = running_tasks(&h, cx);
        tasks.len() == 1 && tasks[0].id != service && tasks[0].port.is_some()
    });
    settle(cx);
    assert_eq!(terminal_group(&h, cx), TabGroup::Terminal);
    assert_eq!(active_terminal(&h, cx), Some(shell));
    let restarted = running_tasks(&h, cx)[0].id;
    h.click("terminal-group-services", cx);
    assert_eq!(active_terminal(&h, cx), Some(restarted));

    // The last service closing leaves an empty list, not a hidden panel.
    h.with_app(cx, |app, _, cx| app.stop_java_task(restarted, cx));
    pump_until(cx, "the stop", |cx| {
        cx.read(|cx| {
            h.app
                .read(cx)
                .terminal
                .read(cx)
                .tab_title(restarted)
                .is_none()
        })
    });
    settle(cx);
    assert!(h.terminal_visible(cx));
    assert_eq!(terminal_group(&h, cx), TabGroup::Services);
    assert_eq!(active_terminal(&h, cx), None);
    h.click("terminal-group-shells", cx);
    assert_eq!(active_terminal(&h, cx), Some(shell));
    stop_everything(&h, cx);
}

/// A reactor `ws` with services `alpha` and `beta`. Its fake `mvnw` logs every
/// call to `ran.txt`; an install takes a moment and fails when `fail` exists.
#[cfg(unix)]
fn reactor(h: &Harness, cx: &mut TestAppContext) -> PathBuf {
    let root = maven_project(
        h,
        "ws",
        "case \"$*\" in\n\
         *install*) echo \"begin $*\" >> ran.txt; sleep 1; echo end >> ran.txt; [ ! -f fail ];;\n\
         *) echo \"run $*\" >> ran.txt; trap 'exit 0' INT TERM; while true; do sleep 0.1; done;;\n\
         esac",
    );
    std::fs::write(
        root.join("pom.xml"),
        "<module>alpha</module><module>beta</module>",
    )
    .unwrap();
    for name in ["alpha", "beta"] {
        let module = root.join(name);
        std::fs::create_dir_all(module.join("src/main/java")).unwrap();
        std::fs::write(
            module.join("pom.xml"),
            "<artifactId>spring-boot-starter</artifactId>",
        )
        .unwrap();
        std::fs::write(
            module.join("src/main/java/App.java"),
            format!("@SpringBootApplication\nclass {name}App {{ public static void main(String[] a) {{}} }}"),
        )
        .unwrap();
    }
    h.open_folder(&root, cx);
    let jdk = fake_jdk(h, "jdk21", "21.0.2");
    h.with_app(cx, |app, window, cx| app.register_jdk(&jdk, window, cx));
    pump_until(cx, "the scan", |cx| {
        cx.read(|cx| h.app.read(cx).java_services.len() == 2)
    });
    root
}

/// `ran.txt` with each line cut to its first word.
#[cfg(unix)]
fn steps(root: &Path) -> Vec<String> {
    std::fs::read_to_string(root.join("ran.txt"))
        .unwrap_or_default()
        .lines()
        .map(|l| l.split(' ').next().unwrap_or_default().to_string())
        .collect()
}

#[cfg(unix)]
fn nothing_pending(h: &Harness, cx: &mut TestAppContext) -> bool {
    cx.read(|cx| h.app.read(cx).java_launching.is_empty())
}

#[cfg(unix)]
#[gpui_kit::test]
fn start_all_builds_a_reactor_once_before_any_service_runs(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let root = reactor(&h, cx);
    h.with_app(cx, |app, window, cx| {
        app.start_all_java_services(window, cx)
    });
    pump_until(cx, "both services", |_| steps(&root).len() == 4);
    settle(cx);
    assert_eq!(steps(&root), ["begin", "end", "run", "run"]);
    let ran = std::fs::read_to_string(root.join("ran.txt")).unwrap();
    assert!(
        ran.starts_with("begin -pl .,alpha,beta,!alpha,!beta -am install -DskipTests\n"),
        "{ran}"
    );
    let names: Vec<String> = running_tasks(&h, cx).into_iter().map(|t| t.name).collect();
    assert_eq!(names.len(), 2, "the build tab is gone: {names:?}");
    assert!(nothing_pending(&h, cx));
    stop_everything(&h, cx);
}

#[cfg(unix)]
#[gpui_kit::test]
fn a_start_during_a_reactor_build_waits_for_its_own_build(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let root = reactor(&h, cx);
    h.with_app(cx, |app, window, cx| app.run_java_service(0, window, cx));
    pump_until(cx, "the first build", |_| !steps(&root).is_empty());
    h.with_app(cx, |app, window, cx| app.run_java_service(1, window, cx));
    pump_until(cx, "both services", |_| steps(&root).len() == 6);
    let installs: Vec<String> = steps(&root).into_iter().filter(|s| s != "run").collect();
    assert_eq!(
        installs,
        ["begin", "end", "begin", "end"],
        "never two at once"
    );
    pump_until(cx, "no pending start", |cx| nothing_pending(&h, cx));
    stop_everything(&h, cx);
}

#[cfg(unix)]
#[gpui_kit::test]
fn a_failed_reactor_build_starts_nothing_and_the_next_one_can(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let root = reactor(&h, cx);
    std::fs::write(root.join("fail"), "").unwrap();
    h.with_app(cx, |app, window, cx| {
        app.start_all_java_services(window, cx)
    });
    pump_until(cx, "the failure", |cx| {
        steps(&root).len() == 2 && nothing_pending(&h, cx)
    });
    settle(cx);
    assert_eq!(steps(&root), ["begin", "end"]);

    std::fs::remove_file(root.join("fail")).unwrap();
    h.with_app(cx, |app, window, cx| {
        app.start_all_java_services(window, cx)
    });
    pump_until(cx, "both services", |_| steps(&root).len() == 6);
    stop_everything(&h, cx);
}

#[cfg(unix)]
#[gpui_kit::test]
fn stop_all_during_a_reactor_build_starts_nothing(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let root = reactor(&h, cx);
    h.with_app(cx, |app, window, cx| app.run_java_service(0, window, cx));
    pump_until(cx, "the build", |_| !steps(&root).is_empty());
    h.with_app(cx, |app, window, cx| app.run_java_service(1, window, cx));
    h.with_app(cx, |app, window, cx| app.stop_java_tasks(window, cx));
    pump_until(cx, "the stop", |cx| {
        nothing_pending(&h, cx) && running_tasks(&h, cx).is_empty()
    });
    settle(cx);
    assert!(!steps(&root).contains(&"run".to_string()));
}

#[cfg(unix)]
#[gpui_kit::test]
fn closing_the_build_tab_drops_its_services(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let root = reactor(&h, cx);
    h.with_app(cx, |app, window, cx| app.run_java_service(0, window, cx));
    pump_until(cx, "the build", |_| !steps(&root).is_empty());
    let build = running_tasks(&h, cx)[0].id;
    h.with_app(cx, |app, window, cx| {
        app.terminal
            .update(cx, |t, cx| t.close_tab(build, window, cx))
    });
    pump_until(cx, "the drop", |cx| nothing_pending(&h, cx));

    h.with_app(cx, |app, window, cx| app.run_java_service(0, window, cx));
    pump_until(cx, "the service", |_| {
        steps(&root).contains(&"run".to_string())
    });
    stop_everything(&h, cx);
}

#[cfg(unix)]
#[gpui_kit::test]
fn java_view_shows_services_and_maven_together_and_folds(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let ws = h.folder("ws");
    std::fs::write(ws.join("pom.xml"), "<project/>").unwrap();
    spring_service(&h, "alpha", 8081);
    open_services(&h, 1, cx);
    assert!(
        !h.has("status-maven", cx) && !h.has("status-java-services", cx),
        "no status-bar menus any more"
    );

    h.click("sidebar-java", cx);
    assert!(h.has("java-service-0", cx), "services");
    assert!(h.has("java-task-0-0", cx), "Maven tasks, same panel");

    h.click("java-section-maven", cx);
    assert!(!h.has("java-task-0-0", cx), "Maven folded");
    assert!(h.has("java-service-0", cx), "Services stay open");
    h.click("java-section-services", cx);
    assert!(!h.has("java-service-0", cx), "Services folded");
    assert!(h.has("java-start-all", cx), "the header keeps its toolbar");
    h.click("java-section-maven", cx);
    assert!(h.has("java-task-0-0", cx));
}

#[gpui_kit::test]
fn java_view_is_remembered_and_absent_from_other_folders(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let proj = h.folder("proj");
    std::fs::write(proj.join("pom.xml"), "<project/>").unwrap();
    h.open_folder(&proj, cx);
    h.click("sidebar-java", cx);
    assert!(h.has("java-section-maven", cx));
    assert!(!h.has("java-section-services", cx), "nothing to run");

    let plain = h.folder("plain");
    h.open_folder(&plain, cx);
    assert!(!h.has("sidebar-java", cx), "no Java button");
    h.open_folder(&proj, cx);
    assert!(h.has("java-section-maven", cx), "restored with the session");

    // The saved view is Java but the build file is gone: Explorer instead.
    h.open_folder(&plain, cx);
    std::fs::remove_file(proj.join("pom.xml")).unwrap();
    h.open_folder(&proj, cx);
    assert!(!h.has("java-section-maven", cx));
    assert!(h.has("tree-new-file", cx), "the file tree is shown");
}

#[cfg(unix)]
#[gpui_kit::test]
fn docker_view_starts_and_stops_one_or_all(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    let folder = h.folder("proj");
    h.open_folder(&folder, cx);
    let fake = h.folder("fake-docker");
    std::os::unix::fs::symlink(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-docker.sh"),
        fake.join("docker"),
    )
    .unwrap();
    std::fs::write(
        fake.join("containers"),
        "aaa\tshop-db-1\tpostgres:16\trunning\tUp\tshop\n\
         bbb\tshop-redis-1\tredis:7\texited\tExited (0)\tshop\n\
         ccc\tloner\tnginx\texited\tExited (0)\t\n",
    )
    .unwrap();
    h.with_app(cx, |app, _, _| app.docker.program = fake.join("docker"));
    let states = |cx: &mut TestAppContext| {
        h.with_app(cx, |app, _, _| {
            app.docker
                .containers
                .iter()
                .map(|c| c.state.clone())
                .collect::<Vec<_>>()
        })
    };
    let calls = || {
        let log = std::fs::read_to_string(fake.join("calls")).unwrap_or_default();
        log.lines()
            .filter(|l| !l.starts_with("ps"))
            .map(str::to_string)
            .collect::<Vec<_>>()
    };

    h.click("sidebar-docker", cx);
    assert!(h.has("docker-row-2", cx), "every container is listed");
    assert!(h.has("docker-stop-0", cx) && !h.has("docker-start-0", cx));
    assert!(h.has("docker-start-1", cx) && !h.has("docker-stop-1", cx));

    h.click("docker-start-1", cx);
    assert_eq!(calls(), ["start bbb"]);
    assert_eq!(states(cx), ["running", "running", "exited"]);
    h.click("docker-stop-0", cx);
    assert_eq!(calls().last().unwrap(), "stop aaa");

    // "All" only names the containers it applies to.
    h.click("docker-start-all", cx);
    assert_eq!(calls().last().unwrap(), "start aaa ccc");
    assert_eq!(states(cx), ["running", "running", "running"]);
    h.click("docker-stop-all", cx);
    assert_eq!(calls().last().unwrap(), "stop aaa bbb ccc");
    assert_eq!(states(cx), ["exited", "exited", "exited"]);

    // The visible view re-reads the list on its own.
    let seeded = std::fs::read_to_string(fake.join("containers")).unwrap();
    std::fs::write(fake.join("containers"), seeded.replace("exited", "running")).unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(4));
    cx.run_until_parked();
    assert_eq!(states(cx), ["running", "running", "running"]);

    std::fs::write(fake.join("fail"), "Cannot connect to the Docker daemon").unwrap();
    h.click("docker-refresh", cx);
    assert!(h.has("docker-message", cx) && !h.has("docker-row-0", cx));
    std::fs::remove_file(fake.join("fail")).unwrap();
    std::fs::write(fake.join("containers"), "").unwrap();
    h.click("docker-refresh", cx);
    assert!(h.has("docker-message", cx), "no containers");

    // Remembered per folder, and nothing is read once the view is left.
    let other = h.folder("other");
    h.open_folder(&other, cx);
    assert!(!h.has("docker-refresh", cx));
    let reads = std::fs::read_to_string(fake.join("calls")).unwrap();
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(10));
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(fake.join("calls")).unwrap(), reads);
    h.open_folder(&folder, cx);
    assert!(h.has("docker-refresh", cx), "restored with the session");
}
