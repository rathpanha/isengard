use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::assets::IconName as LucideIcon;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputState},
    list::ListItem,
    menu::{ContextMenuExt as _, PopupMenu},
    tree::{TreeEvent, TreeItem, TreeState, tree},
    v_flex,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use serde::Deserialize;

use crate::file_tree::{FsNode, GitIgnoreIndex, compute_guide_masks, material_icon, tree_icon};
use crate::java_project::{self, DirRole, JavaKind, ModuleTool};

/// Removes one root folder from the workspace (tree context menu on a root).
#[derive(Action, Clone, PartialEq, Deserialize)]
#[action(namespace = isengard, no_json)]
pub struct RemoveWorkspaceFolder(pub PathBuf);

/// Renames a tree path (context menu).
#[derive(Action, Clone, PartialEq, Deserialize)]
#[action(namespace = isengard, no_json)]
pub struct RenamePath(pub PathBuf);

/// Shows a tree path in the OS file manager (context menu).
#[derive(Action, Clone, PartialEq, Deserialize)]
#[action(namespace = isengard, no_json)]
pub struct RevealPath(pub PathBuf);

/// Context-menu label for [`RevealPath`], named after the platform's file manager.
const REVEAL_LABEL: &str = if cfg!(target_os = "macos") {
    "Reveal in Finder"
} else if cfg!(target_os = "windows") {
    "Reveal in File Explorer"
} else {
    "Reveal in File Manager"
};

/// Moves a tree path to the OS Trash (context menu).
#[derive(Action, Clone, PartialEq, Deserialize)]
#[action(namespace = isengard, no_json)]
pub struct DeletePath(pub PathBuf);

/// Puts a tree path on the tree clipboard to be moved by Paste (context menu).
#[derive(Action, Clone, PartialEq, Deserialize)]
#[action(namespace = isengard, no_json)]
pub struct CutPath(pub PathBuf);

/// Puts a tree path on the tree clipboard to be copied by Paste (context menu).
#[derive(Action, Clone, PartialEq, Deserialize)]
#[action(namespace = isengard, no_json)]
pub struct CopyPath(pub PathBuf);

/// Pastes the tree clipboard next to / into this path (context menu): a folder
/// receives it, a file's parent does.
#[derive(Action, Clone, PartialEq, Deserialize)]
#[action(namespace = isengard, no_json)]
pub struct PastePath(pub PathBuf);

/// Creates a new file inside this directory (tree context menu).
#[derive(Action, Clone, PartialEq, Deserialize)]
#[action(namespace = isengard, no_json)]
pub struct NewFileIn(pub PathBuf);

/// Creates a new folder inside this directory (tree context menu).
#[derive(Action, Clone, PartialEq, Deserialize)]
#[action(namespace = isengard, no_json)]
pub struct NewFolderIn(pub PathBuf);

/// Creates a Java type of `kind` in this directory (tree New ▸ menu).
#[derive(Action, Clone, PartialEq, Deserialize)]
#[action(namespace = isengard, no_json)]
pub struct NewJavaIn {
    pub dir: PathBuf,
    pub kind: JavaKind,
}

/// Creates a Java package (`a.b.c` nests) in this directory.
#[derive(Action, Clone, PartialEq, Deserialize)]
#[action(namespace = isengard, no_json)]
pub struct NewPackageIn(pub PathBuf);

/// Creates a Maven / Gradle module in this folder (`spring`: Spring Boot starter).
#[derive(Action, Clone, PartialEq, Deserialize)]
#[action(namespace = isengard, no_json)]
pub struct NewModuleIn {
    pub dir: PathBuf,
    pub spring: bool,
}

/// Lists an existing folder with a `pom.xml` in its parent pom's `<modules>`.
#[derive(Action, Clone, PartialEq, Deserialize)]
#[action(namespace = isengard, no_json)]
pub struct AddAsModule(pub PathBuf);

/// Copies `pkg.Name` of a `.java` file to the system clipboard.
#[derive(Action, Clone, PartialEq, Deserialize)]
#[action(namespace = isengard, no_json)]
pub struct CopyQualifiedName(pub PathBuf);

/// Copies a `.java` file's path below its source root to the system clipboard.
#[derive(Action, Clone, PartialEq, Deserialize)]
#[action(namespace = isengard, no_json)]
pub struct CopySourcePath(pub PathBuf);

/// Runs the `main` class of this `.java` file (a Services entry).
#[derive(Action, Clone, PartialEq, Deserialize)]
#[action(namespace = isengard, no_json)]
pub struct RunJavaFile(pub PathBuf);

/// Re-imports the Maven / Gradle projects in the language server.
#[derive(Action, Clone, PartialEq, Deserialize)]
#[action(namespace = isengard, no_json)]
pub struct ReloadJavaProject;

/// Expands or collapses a folder row. Dispatched on click (not mouse-down) so
/// starting a drag on a folder does not toggle it.
#[derive(Action, Clone, PartialEq, Deserialize)]
#[action(namespace = isengard, no_json)]
pub struct ToggleDir {
    pub path: PathBuf,
    pub expand: bool,
}

/// Ctrl/Cmd+click: adds or removes a row from the multi-selection.
#[derive(Action, Clone, PartialEq, Deserialize)]
#[action(namespace = isengard, no_json)]
pub struct ToggleMark {
    pub path: PathBuf,
    /// The row that was selected just before this click (becomes part of the
    /// selection on the first Ctrl-click).
    pub prev: Option<PathBuf>,
}

/// Plain click: drops the multi-selection.
#[derive(Action, Clone, PartialEq, Deserialize)]
#[action(namespace = isengard, no_json)]
pub struct ClearMarks;

/// Moves `from` into the directory `to_dir` (tree drag-and-drop).
#[derive(Action, Clone, PartialEq, Deserialize)]
#[action(namespace = isengard, no_json)]
pub struct MovePath {
    pub from: PathBuf,
    pub to_dir: PathBuf,
}

/// Reorders a workspace root: before `before`, or last when `None`. The first
/// root is the agent's primary folder.
#[derive(Action, Clone, PartialEq, Deserialize)]
#[action(namespace = isengard, no_json)]
pub struct ReorderRoot {
    pub folder: PathBuf,
    pub before: Option<PathBuf>,
}

/// Drag payload for a tree row.
#[derive(Clone, Debug)]
pub struct TreeEntryDrag {
    pub path: PathBuf,
    /// Every top-level path the drag moves: the whole multi-selection when the
    /// dragged row is part of it, else just `path`.
    pub paths: Vec<PathBuf>,
    pub label: SharedString,
    pub is_dir: bool,
    pub dark: bool,
    /// A workspace root row (multi-root): dropping reorders instead of moving.
    pub is_root: bool,
}

/// Drag preview: icon + name.
pub struct TreeDragPreview {
    drag: TreeEntryDrag,
}

impl Render for TreeDragPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .gap_2()
            .items_center()
            .px_3()
            .py_1()
            .bg(cx.theme().tab_active)
            .border_1()
            .border_color(cx.theme().border)
            .text_sm()
            .text_color(cx.theme().foreground)
            .child(tree_icon(
                &self.drag.path,
                self.drag.is_dir,
                false,
                false,
                self.drag.dark,
            ))
            .child(if self.drag.paths.len() > 1 {
                SharedString::from(format!("{} items", self.drag.paths.len()))
            } else {
                self.drag.label.clone()
            })
    }
}

/// Drops paths that live inside another path of the set (moving / deleting the
/// folder already covers them), keeping order.
pub fn top_level(paths: &[PathBuf]) -> Vec<PathBuf> {
    paths
        .iter()
        .filter(|p| !paths.iter().any(|q| q != *p && p.starts_with(q)))
        .cloned()
        .collect()
}

/// Whether dragging `from` into `to_dir` is a real move: not onto itself, not
/// into its own subtree, and not into the folder it already lives in.
pub fn move_allowed(from: &Path, to_dir: &Path) -> bool {
    to_dir != from && !to_dir.starts_with(from) && from.parent() != Some(to_dir)
}

/// Whether dropping root `from` before `before` (or last) changes the order.
pub fn reorder_allowed(roots: &[PathBuf], from: &Path, before: Option<&Path>) -> bool {
    let Some(from_ix) = roots.iter().position(|r| r == from) else {
        return false;
    };
    match before {
        Some(target) => roots
            .iter()
            .position(|r| r == target)
            .is_some_and(|to_ix| to_ix != from_ix && to_ix != from_ix + 1),
        None => from_ix + 1 != roots.len(),
    }
}

/// Separates a directory path from the suffix of its placeholder child's id.
const PLACEHOLDER_SUFFIX: &str = "\u{0}placeholder";
/// Temporary New File / New Folder row while the name is being typed.
const CREATING_SUFFIX: &str = "\u{0}creating";
/// Horizontal space per tree depth level (indent guide column width).
const INDENT_COL: f32 = 16.;

/// Inline edit target shown in the tree (rename existing, or create under a dir).
#[derive(Clone, Debug)]
pub enum TreeEditTarget {
    Rename(PathBuf),
    NewFile { parent: PathBuf },
    NewFolder { parent: PathBuf },
    NewJava { parent: PathBuf, kind: JavaKind },
    NewPackage { parent: PathBuf },
    NewModule { parent: PathBuf, spring: bool },
}

impl TreeEditTarget {
    pub fn row_id(&self) -> SharedString {
        match self {
            Self::Rename(path) => SharedString::from(path.to_string_lossy().into_owned()),
            Self::NewFile { parent }
            | Self::NewFolder { parent }
            | Self::NewJava { parent, .. }
            | Self::NewPackage { parent }
            | Self::NewModule { parent, .. } => {
                SharedString::from(format!("{}{CREATING_SUFFIX}", parent.to_string_lossy()))
            }
        }
    }

    pub fn is_folder_icon(&self) -> bool {
        matches!(
            self,
            Self::NewFolder { .. } | Self::NewPackage { .. } | Self::NewModule { .. }
        )
    }

    /// Parent directory and whether the temporary row is a folder, for the
    /// create variants.
    pub fn creating(&self) -> Option<(PathBuf, bool)> {
        match self {
            Self::Rename(_) => None,
            Self::NewFile { parent } | Self::NewJava { parent, .. } => {
                Some((parent.clone(), false))
            }
            Self::NewFolder { parent }
            | Self::NewPackage { parent }
            | Self::NewModule { parent, .. } => Some((parent.clone(), true)),
        }
    }
}

/// The workspace's lazily-loaded folder tree, rendered with GPUI Kit's `Tree`.
///
/// `FsNode`s are the source of truth; they are converted to `TreeItem`s whenever
/// the roots change or a directory is loaded for the first time. With one root
/// its children are the top level (a plain folder); with several, each root is
/// a top-level item (a multi-root workspace).
pub struct FileTreePanel {
    roots: Vec<FsNode>,
    state: Entity<TreeState>,
    gitignores: GitIgnoreIndex,
    /// Parent dir + is_folder while an inline New File/Folder row is open.
    creating: Option<(PathBuf, bool)>,
    /// Git dirty file paths → porcelain letter (`M` / `?` / `D` / …).
    git_file_status: HashMap<PathBuf, char>,
    /// Ancestor folders with a rolled-up dirty letter for label tint.
    git_folder_status: HashMap<PathBuf, char>,
    /// The tree clipboard (path, is_cut): gates Paste and marks the source row.
    clipboard: Option<(Vec<PathBuf>, bool)>,
    /// Ctrl/Cmd-click multi-selection (never workspace roots). Empty = just the
    /// Kit single selection.
    marked: Vec<PathBuf>,
    /// Java role of each folder row, filled on first paint and cleared by every
    /// [`Self::sync`] (a build file appearing goes through one).
    roles: Rc<RefCell<HashMap<PathBuf, DirInfo>>>,
}

/// What the Java tree shows for a folder: its role icon and whether it is a
/// build output (`target/`, `build/` of a module) to dim.
#[derive(Clone, Copy, Default)]
struct DirInfo {
    role: Option<DirRole>,
    build_output: bool,
}

fn dir_info(path: &Path) -> DirInfo {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    DirInfo {
        role: java_project::dir_role(path),
        build_output: matches!(name, "target" | "build")
            && path.parent().is_some_and(java_project::is_module),
    }
}

/// Material folder glyph for a Java role.
fn role_icon(role: DirRole, expanded: bool) -> AnyElement {
    let base = match role {
        DirRole::Module => "folder-packages",
        DirRole::Source => "folder-src",
        DirRole::TestSource => "folder-test",
        DirRole::Resources | DirRole::TestResources => "folder-resource",
        DirRole::Package => "folder-java",
    };
    let name = if expanded {
        format!("{base}-open")
    } else {
        base.to_string()
    };
    material_icon(&name, 16.)
}

impl FileTreePanel {
    pub fn new(cx: &mut App) -> Self {
        Self {
            roots: Vec::new(),
            state: cx.new(|cx| TreeState::new(cx)),
            gitignores: GitIgnoreIndex::default(),
            creating: None,
            git_file_status: HashMap::new(),
            git_folder_status: HashMap::new(),
            clipboard: None,
            marked: Vec::new(),
            roles: Rc::new(RefCell::new(HashMap::new())),
        }
    }

    /// Visible row labels in order (tests).
    #[cfg(test)]
    pub fn visible_labels(&self, cx: &App) -> Vec<String> {
        let state = self.state.read(cx);
        (0..)
            .map_while(|ix| state.entry(ix))
            .map(|e| e.item().label.to_string())
            .collect()
    }

    /// Row currently marked cut (`true`) or copied (`false`), if any.
    #[cfg(test)]
    pub fn clipboard(&self) -> Option<(&[PathBuf], bool)> {
        self.clipboard.as_ref().map(|(p, cut)| (p.as_slice(), *cut))
    }

    /// Adds / removes `path` from the multi-selection. The first Ctrl-click also
    /// pulls in the row that was selected before it.
    pub fn toggle_mark(&mut self, path: &Path, prev: Option<PathBuf>, cx: &mut App) {
        if self.marked.is_empty()
            && let Some(prev) = prev
            && prev != path
            && !self.roots.iter().any(|r| r.path() == prev)
        {
            self.marked.push(prev);
        }
        if let Some(ix) = self.marked.iter().position(|p| p == path) {
            self.marked.remove(ix);
        } else {
            self.marked.push(path.to_path_buf());
        }
        self.state.update(cx, |_, cx| cx.notify());
    }

    pub fn clear_marks(&mut self, cx: &mut App) {
        if !self.marked.is_empty() {
            self.marked.clear();
            self.state.update(cx, |_, cx| cx.notify());
        }
    }

    /// What an action on `path` applies to: the whole multi-selection when `path`
    /// is in it, else just `path`. Nested paths are folded into their folder.
    pub fn targets_for(&self, path: &Path) -> Vec<PathBuf> {
        if self.marked.len() > 1 && self.marked.iter().any(|p| p == path) {
            top_level(&self.marked)
        } else {
            vec![path.to_path_buf()]
        }
    }

    /// Targets of a keyboard action: the multi-selection, else the selected row.
    pub fn selection_targets(&self, cx: &App) -> Vec<PathBuf> {
        if self.marked.len() > 1 {
            top_level(&self.marked)
        } else {
            self.selected_path(cx).into_iter().collect()
        }
    }

    /// Mirrors the app's tree clipboard (it lives on the app) so Paste is offered
    /// and the cut / copied row shows an indicator.
    pub fn set_clipboard(&mut self, clipboard: Option<(Vec<PathBuf>, bool)>, cx: &mut App) {
        self.clipboard = clipboard;
        self.state.update(cx, |_, cx| cx.notify());
    }

    /// Tint explorer labels from Source Control porcelain (files + parent folders).
    pub fn set_git_dirty(&mut self, changes: Vec<(PathBuf, char)>, cx: &mut App) {
        self.git_file_status.clear();
        self.git_folder_status.clear();
        let roots: Vec<PathBuf> = self.roots.iter().map(|r| r.path().to_path_buf()).collect();
        let mut folder_letters: HashMap<PathBuf, Vec<char>> = HashMap::new();
        for (path, status) in changes {
            self.git_file_status.insert(path.clone(), status);
            for ancestor in git_ancestors_in_roots(&path, &roots) {
                folder_letters.entry(ancestor).or_default().push(status);
            }
        }
        for (folder, letters) in folder_letters {
            if let Some(rollup) = rollup_git_status(&letters) {
                self.git_folder_status.insert(folder, rollup);
            }
        }
        self.state.update(cx, |_, cx| cx.notify());
    }

    pub fn state(&self) -> &Entity<TreeState> {
        &self.state
    }

    pub fn is_open(&self) -> bool {
        !self.roots.is_empty()
    }

    /// Replaces the roots, keeping the loaded/expanded state of roots that remain.
    /// New roots start expanded (single-root needs that so children show; multi-root
    /// first open expands all). Session restore then calls [`Self::expand_paths`].
    pub fn set_folders(&mut self, folders: &[PathBuf], cx: &mut App) {
        let mut previous = std::mem::take(&mut self.roots);
        self.roots = folders
            .iter()
            .map(
                |folder| match previous.iter().position(|node| node.path() == folder) {
                    Some(ix) => previous.swap_remove(ix),
                    None => {
                        let mut root = FsNode::from_path(folder);
                        root.set_expanded(true);
                        root
                    }
                },
            )
            .collect();
        self.refresh_gitignores();
        self.sync(cx);
    }

    /// Paths of directories that are currently expanded (nested under collapsed
    /// ancestors are omitted — they are not visible).
    pub fn expanded_paths(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for root in &self.roots {
            root.collect_expanded(&mut out);
        }
        out
    }

    /// Applies saved expand state: multi-root roots not listed stay collapsed;
    /// each path (and its ancestors) is expanded and loaded, then the tree syncs.
    pub fn expand_paths(&mut self, paths: &[PathBuf], cx: &mut App) {
        let want: HashSet<PathBuf> = paths.iter().cloned().collect();
        if self.roots.len() > 1 {
            for root in &mut self.roots {
                let expand = want.contains(root.path());
                root.set_expanded(expand);
            }
        }
        for path in paths {
            for root in &mut self.roots {
                if path.starts_with(root.path()) {
                    root.expand_toward(path);
                    break;
                }
            }
        }
        self.refresh_gitignores();
        self.sync(cx);
    }

    /// Keeps `FsNode`s in step with the tree's expand/collapse events.
    pub fn handle_event(&mut self, event: &TreeEvent, cx: &mut App) {
        let (id, expanded) = match event {
            TreeEvent::Expanded(id) => (id, true),
            TreeEvent::Collapsed(id) => (id, false),
        };
        let path = Path::new(id.as_ref());
        let Some(node) = self.roots.iter_mut().find_map(|root| root.find_mut(path)) else {
            return;
        };
        if node.set_expanded(expanded) {
            // Nested `.gitignore` may have appeared under the newly loaded dir.
            self.refresh_gitignores();
            self.sync(cx);
        }
    }

    /// Row click on a folder. Kit's own mouse-down toggle is suppressed (see the
    /// row's mouse-down), so unlike [`Self::handle_event`] the Kit tree has not
    /// flipped its state yet: always rebuild from the `FsNode`s.
    pub fn set_dir_expanded(&mut self, path: &Path, expand: bool, cx: &mut App) {
        let Some(node) = self.roots.iter_mut().find_map(|root| root.find_mut(path)) else {
            return;
        };
        if node.set_expanded(expand) {
            self.refresh_gitignores();
        }
        self.sync(cx);
    }

    /// Highlights `path` in the tree if it is currently visible.
    pub fn select_path(&self, path: &Path, cx: &mut App) {
        let id = SharedString::from(path.to_string_lossy().into_owned());
        self.state.update(cx, |state, cx| {
            let ix = state.index_of(&id);
            state.set_selected_index(ix, cx);
        });
    }

    /// Currently selected tree path, if any (placeholder rows resolve to their dir).
    pub fn selected_path(&self, cx: &App) -> Option<PathBuf> {
        let id = self.state.read(cx).selected_item()?.id.clone();
        let raw = id.as_ref();
        let path = raw.strip_suffix(PLACEHOLDER_SUFFIX).unwrap_or(raw);
        Some(PathBuf::from(path))
    }

    /// Expands `dir`, reloads its children from disk, and syncs the Kit tree.
    pub fn refresh_dir(&mut self, dir: &Path, cx: &mut App) {
        for root in &mut self.roots {
            if dir == root.path() || dir.starts_with(root.path()) {
                root.expand_toward(dir);
                if let Some(node) = root.find_mut(dir) {
                    node.reload_children();
                }
                break;
            }
        }
        self.refresh_gitignores();
        self.sync(cx);
    }

    /// Re-reads every already-loaded directory in `dirs` (file watcher). Never
    /// expands or collapses anything; one sync for the whole batch.
    pub fn refresh_loaded_dirs<'a>(
        &mut self,
        dirs: impl IntoIterator<Item = &'a Path>,
        cx: &mut App,
    ) {
        let mut changed = false;
        for dir in dirs {
            let node = self.roots.iter_mut().find_map(|root| root.find_mut(dir));
            if let Some(node) = node
                && node.children().is_some()
            {
                node.refresh_children();
                changed = true;
            }
        }
        if changed {
            self.refresh_gitignores();
            self.sync(cx);
        }
    }

    /// Shows or clears the temporary New File / New Folder row under `parent`.
    pub fn set_creating(&mut self, creating: Option<(PathBuf, bool)>, cx: &mut App) {
        self.creating = creating;
        if let Some((dir, _)) = &self.creating {
            for root in &mut self.roots {
                if dir == root.path() || dir.starts_with(root.path()) {
                    root.expand_toward(dir);
                    break;
                }
            }
        }
        self.refresh_gitignores();
        self.sync(cx);
        if let Some((dir, _)) = &self.creating {
            let id = SharedString::from(format!("{}{CREATING_SUFFIX}", dir.to_string_lossy()));
            self.state.update(cx, |state, cx| {
                let ix = state.index_of(&id);
                state.set_selected_index(ix, cx);
            });
        }
    }

    fn refresh_gitignores(&mut self) {
        let roots: Vec<PathBuf> = self.roots.iter().map(|r| r.path().to_path_buf()).collect();
        self.gitignores.rebuild(&roots);
    }

    fn sync(&self, cx: &mut App) {
        self.roles.borrow_mut().clear();
        let creating = self
            .creating
            .as_ref()
            .map(|(p, is_folder)| (p.as_path(), *is_folder));
        let items: Vec<TreeItem> = match self.roots.as_slice() {
            [root] => {
                let mut items: Vec<TreeItem> = root
                    .children()
                    .unwrap_or_default()
                    .iter()
                    .map(|n| to_tree_item(n, creating))
                    .collect();
                if creating.is_some_and(|(p, _)| p == root.path()) {
                    inject_creating_row(&mut items, root.path(), creating.unwrap().1);
                }
                items
            }
            roots => roots
                .iter()
                .map(|root| to_root_item(root, creating))
                .collect(),
        };
        self.state.update(cx, |state, cx| {
            let selected = state.selected_item().map(|item| item.id.clone());
            state.set_items(items, cx);
            if let Some(id) = selected {
                let ix = state.index_of(&id);
                state.set_selected_index(ix, cx);
            }
        });
    }

    /// Renders the file tree.
    /// `title` — folder or workspace display name in the toolbar (left).
    /// `on_open_file(path, permanent, …)` — `permanent` is true on double-click.
    /// `edit` — when set, that row shows an inline name `Input` instead of the label.
    pub fn render(
        &self,
        title: SharedString,
        edit: Option<(&TreeEditTarget, &Entity<InputState>)>,
        on_open_file: impl Fn(PathBuf, bool, &mut Window, &mut App) + 'static,
        cx: &App,
    ) -> AnyElement {
        let theme = cx.theme();
        let multi_root = self.roots.len() > 1;
        // Single-root hides the root row, so blank-space create targets that folder.
        // Multi-root: each root is clickable; blank space still creates in the first root.
        let blank_create_root = self.roots.first().map(|r| r.path().to_path_buf());
        // Row + panel ContextMenus both hover (Normal hitboxes); row right-click
        // sets this so the blank-space menu builder returns empty.
        let blank_menu_blocked = Rc::new(Cell::new(false));
        let clipboard = self.clipboard.clone();
        let can_paste = clipboard.is_some();
        let marked = Rc::new(self.marked.clone());
        let on_open_file = Rc::new(on_open_file);
        let tree_state = self.state.clone();
        let edit_id = edit.map(|(target, _)| target.row_id());
        let edit_id_none = edit_id.is_none();
        let edit_folder_icon = edit
            .map(|(target, _)| target.is_folder_icon())
            .unwrap_or(false);
        let edit_input = edit.map(|(_, input)| input.clone());
        let guide_masks = Rc::new(compute_guide_masks(self.state.read(cx)));
        let ignored_paths = Rc::new({
            let state = self.state.read(cx);
            let mut set = HashSet::new();
            let mut ix = 0;
            while let Some(entry) = state.entry(ix) {
                let path = PathBuf::from(entry.item().id.as_ref());
                if !path.to_string_lossy().contains(PLACEHOLDER_SUFFIX)
                    && !path.to_string_lossy().contains(CREATING_SUFFIX)
                    && self.gitignores.is_ignored_as(&path, entry.is_folder())
                {
                    set.insert(path);
                }
                ix += 1;
            }
            set
        });
        let root_paths: Rc<Vec<PathBuf>> =
            Rc::new(self.roots.iter().map(|r| r.path().to_path_buf()).collect());
        let blank_roots = root_paths.clone();
        let roles = self.roles.clone();
        let git_files = Rc::new(self.git_file_status.clone());
        let git_folders = Rc::new(self.git_folder_status.clone());

        let blank_menu_blocked_row = blank_menu_blocked.clone();
        let tree_el = tree(&self.state, move |ix, entry, _selected, _window, cx| {
            let item = entry.item();
            let is_placeholder = item.id.ends_with(PLACEHOLDER_SUFFIX);
            let is_creating = item.id.ends_with(CREATING_SUFFIX);
            let path = PathBuf::from(item.id.as_ref());
            let is_missing_root = entry.depth() == 0 && entry.is_disabled();
            let is_editing = edit_id.as_ref().is_some_and(|id| id == &item.id);
            let is_dir = entry.is_folder() || is_missing_root || (is_creating && edit_folder_icon);
            let info = if is_dir && !is_placeholder && !is_creating && !is_missing_root {
                *roles
                    .borrow_mut()
                    .entry(path.clone())
                    .or_insert_with(|| dir_info(&path))
            } else {
                DirInfo::default()
            };
            let git_ignored = !is_placeholder
                && !is_creating
                && (info.build_output || ignored_paths.contains(&path));
            let git_letter = (!is_placeholder && !is_creating)
                .then(|| {
                    if is_dir {
                        git_folders.get(&path).copied()
                    } else {
                        git_files.get(&path).copied()
                    }
                })
                .flatten();
            let icon = (!is_placeholder).then(|| {
                if let Some(role) = info
                    .role
                    .filter(|_| !is_creating && !(multi_root && entry.depth() == 0))
                {
                    return role_icon(role, entry.is_expanded());
                }
                let icon_path = if is_creating {
                    PathBuf::from(if edit_folder_icon {
                        "New Folder"
                    } else {
                        "untitled.txt"
                    })
                } else {
                    path.clone()
                };
                tree_icon(
                    &icon_path,
                    is_dir,
                    entry.is_expanded(),
                    multi_root && entry.depth() == 0,
                    cx.theme().is_dark(),
                )
            });
            let on_open_file = on_open_file.clone();
            let tree_state = tree_state.clone();
            let is_file = !entry.is_folder() && !is_placeholder && !is_creating;
            let toggle_on_click =
                entry.is_folder() && !is_placeholder && !is_creating && !is_missing_root;
            let expanded_now = entry.is_expanded();
            let row_input = edit_input.clone().filter(|_| is_editing);
            let base_path = PathBuf::from(
                item.id
                    .strip_suffix(PLACEHOLDER_SUFFIX)
                    .unwrap_or(item.id.as_ref()),
            );
            let draggable = !is_placeholder
                && !is_creating
                && !is_editing
                && !entry.is_disabled()
                && !is_missing_root;
            let row_is_root = multi_root && entry.depth() == 0;
            let root_paths = root_paths.clone();
            let is_marked = !is_placeholder && !is_creating && marked.contains(&path);
            let has_marks = !marked.is_empty();
            let mark_path = path.clone();
            let drag_payload = TreeEntryDrag {
                path: path.clone(),
                paths: if is_marked && marked.len() > 1 {
                    top_level(&marked)
                } else {
                    vec![path.clone()]
                },
                label: item.label.clone(),
                is_dir,
                dark: cx.theme().is_dark(),
                is_root: row_is_root,
            };
            let drop_dir: Option<PathBuf> = if is_creating {
                None
            } else if is_placeholder || is_dir {
                Some(base_path)
            } else {
                base_path.parent().map(Path::to_path_buf)
            };
            let clip_mark = clipboard
                .as_ref()
                .filter(|(clip, _)| !is_placeholder && !is_creating && clip.contains(&path))
                .map(|(_, cut)| *cut);
            let guides = guide_masks.get(ix).cloned().unwrap_or_default();
            let guide_color = cx.theme().sidebar_border;
            let muted = cx.theme().muted_foreground;

            // Kit re-applies `.selected()` from its single selection after this
            // callback, so marked rows get the same active fill directly.
            let marked_bg = if cx.theme().list.active_highlight {
                cx.theme().list_active
            } else {
                cx.theme().accent
            };
            ListItem::new(ix)
                .when(is_marked, |item| item.bg(marked_bg))
                .w_full()
                .min_w_0()
                // Kit's ListItem defaults to py_1 / px_3 — py gaps break
                // guides; px would inset the hover. Zero both; inset the
                // row content instead so hover is full-bleed.
                .py_0()
                .px_0()
                .when(!entry.is_disabled() && !is_editing, |item| {
                    item.cursor_pointer()
                })
                .rounded(cx.theme().radius)
                // Kit selects on mouse-down but does not focus the Tree;
                // without this, Delete/F2 stay bound to the editor.
                .when(!is_editing && !entry.is_disabled(), |item| {
                    let blank_menu_blocked = blank_menu_blocked_row.clone();
                    item.on_mouse_down(MouseButton::Left, {
                        let tree_state = tree_state.clone();
                        move |ev: &MouseDownEvent, window, cx| {
                            // Read before moving the selection: the first
                            // Ctrl-click keeps the row that was selected.
                            let prev = tree_state
                                .read(cx)
                                .selected_item()
                                .map(|item| item.id.as_ref())
                                .map(|id| id.strip_suffix(PLACEHOLDER_SUFFIX).unwrap_or(id))
                                .map(PathBuf::from);
                            tree_state.update(cx, |state, cx| {
                                state.focus(window, cx);
                                state.set_selected_index(Some(ix), cx);
                            });
                            // Ctrl/Cmd-click builds a multi-selection; a plain
                            // click starts over.
                            if ev.modifiers.secondary() {
                                window.dispatch_action(
                                    Box::new(ToggleMark {
                                        path: mark_path.clone(),
                                        prev,
                                    }),
                                    cx,
                                );
                            } else if has_marks {
                                window.dispatch_action(Box::new(ClearMarks), cx);
                            }
                            // Kit expands a folder on mouse-down, before we
                            // know whether this press is a drag. Keep it from
                            // seeing the press; folders toggle on click below.
                            cx.stop_propagation();
                        }
                    })
                    .on_mouse_down(
                        MouseButton::Right,
                        move |_, window, cx| {
                            blank_menu_blocked.set(true);
                            tree_state.update(cx, |state, cx| state.focus(window, cx));
                        },
                    )
                })
                .when(draggable, |item| {
                    item.on_drag(drag_payload, |drag, _, _, cx| {
                        cx.new(|_| TreeDragPreview { drag: drag.clone() })
                    })
                })
                .when_some(drop_dir, |item, dir| {
                    // No `can_drop`: GPUI then skips this row's listener on a
                    // refused drop, leaving the drag alive for the panel's
                    // blank-space handler (it would move the item to the root)
                    // and the hover painted. Handle every drop; gate inside.
                    let allowed = {
                        let dir = dir.clone();
                        Rc::new(move |d: &TreeEntryDrag| {
                            if d.is_root {
                                // Roots only reorder, and only onto another root.
                                row_is_root && reorder_allowed(&root_paths, &d.path, Some(&dir))
                            } else {
                                d.paths.iter().any(|p| move_allowed(p, &dir))
                            }
                        })
                    };
                    let allowed_over = allowed.clone();
                    item.drag_over::<TreeEntryDrag>(move |this, d, _, cx| {
                        if allowed_over(d) {
                            this.bg(cx.theme().drop_target)
                        } else {
                            this
                        }
                    })
                    .on_drop(move |d: &TreeEntryDrag, window, cx| {
                        if !allowed(d) {
                            return;
                        }
                        if d.is_root {
                            window.dispatch_action(
                                Box::new(ReorderRoot {
                                    folder: d.path.clone(),
                                    before: Some(dir.clone()),
                                }),
                                cx,
                            );
                        } else {
                            for from in d.paths.iter().filter(|p| move_allowed(p, &dir)) {
                                window.dispatch_action(
                                    Box::new(MovePath {
                                        from: from.clone(),
                                        to_dir: dir.clone(),
                                    }),
                                    cx,
                                );
                            }
                        }
                    })
                })
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_stretch()
                        .px_3()
                        // Do not overflow_hidden here — guide lines extend
                        // 1px past the row to meet the next segment.
                        .children(guides.into_iter().map(|continues| {
                            // Absolute line with 1px overlap so segments
                            // still meet if ListItem/list leaves a hairline gap.
                            div().relative().w(px(INDENT_COL)).flex_shrink_0().children(
                                continues.then(|| {
                                    div()
                                        .absolute()
                                        .top(px(-1.))
                                        .bottom(px(-1.))
                                        .left(px((INDENT_COL - 1.) / 2.))
                                        .w(px(1.))
                                        .bg(guide_color)
                                }),
                            )
                        }))
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .min_w_0()
                                .flex_1()
                                .overflow_hidden()
                                .py_0p5()
                                .when(git_ignored && !is_editing, |this| this.opacity(0.6))
                                .when(clip_mark == Some(true), |this| this.opacity(0.5))
                                .children(icon)
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .overflow_hidden()
                                        .when(!is_editing, |this| this.truncate())
                                        .when(is_placeholder, |this| this.text_color(muted))
                                        .when_some(git_letter, |this, letter| {
                                            this.text_color(git_status_label_color(
                                                letter,
                                                cx.theme(),
                                            ))
                                        })
                                        .map(|this| match row_input {
                                            Some(input) => this.child(
                                                Input::new(&input)
                                                    .id("tree-name-input")
                                                    .xsmall()
                                                    .w_full(),
                                            ),
                                            None => this.child(item.label.clone()),
                                        }),
                                )
                                .when_some(clip_mark, |this, cut| {
                                    // Same 16px box as the leading icon, so the
                                    // glyph centres on the row's text line.
                                    this.child(
                                        h_flex()
                                            .size_4()
                                            .flex_shrink_0()
                                            .items_center()
                                            .justify_center()
                                            .text_color(muted)
                                            .child(
                                                Icon::new(if cut {
                                                    LucideIcon::Scissors
                                                } else {
                                                    LucideIcon::Copy
                                                })
                                                .xsmall(),
                                            ),
                                    )
                                }),
                        ),
                )
                .when(!is_editing, |item| {
                    item.on_click(move |ev: &ClickEvent, window, cx| {
                        // Ctrl/Cmd-click only selects: no open, no expand.
                        if ev.modifiers().secondary() {
                            return;
                        }
                        if toggle_on_click {
                            window.dispatch_action(
                                Box::new(ToggleDir {
                                    path: path.clone(),
                                    expand: !expanded_now,
                                }),
                                cx,
                            );
                        }
                        if is_file {
                            on_open_file(path.clone(), ev.click_count() >= 2, window, cx);
                        }
                    })
                })
        })
        .context_menu(move |_, entry, menu, window, cx| {
            let id = entry.item().id.as_ref();
            if id.contains(PLACEHOLDER_SUFFIX) || id.contains(CREATING_SUFFIX) {
                return menu;
            }
            let path = PathBuf::from(id);
            let is_dir = entry.is_folder();
            let is_workspace_root = multi_root && entry.depth() == 0;
            let mut menu = menu;
            if is_dir {
                menu = new_menu(menu, &path, window, cx);
            } else {
                menu = java_file_items(menu, &path);
            }
            menu = menu
                .menu_with_disabled("Cut", Box::new(CutPath(path.clone())), is_workspace_root)
                .menu("Copy", Box::new(CopyPath(path.clone())))
                .menu_with_disabled("Paste", Box::new(PastePath(path.clone())), !can_paste)
                .separator()
                .menu(REVEAL_LABEL, Box::new(RevealPath(path.clone())))
                .separator()
                .menu("Rename", Box::new(RenamePath(path.clone())))
                .menu("Delete", Box::new(DeletePath(path.clone())));
            if is_workspace_root {
                menu = menu.separator().menu(
                    "Remove Folder from Workspace",
                    Box::new(RemoveWorkspaceFolder(path)),
                );
            }
            menu
        })
        // Pin the open folders above the top row; off while an inline name
        // input is open (it must render once).
        .when(edit_id_none, |t| {
            t.sticky(
                StyleRefinement::default().bg(theme.sidebar),
                theme.sidebar_border,
            )
        })
        .size_full()
        .min_w_0()
        .text_color(theme.sidebar_foreground)
        .text_sm();

        // Toolbar: folder/workspace name | New File / New Folder. Parent for
        // create resolved on click: selection's dir, parent of selected file,
        // else first workspace root.
        let toolbar_roots: Vec<PathBuf> =
            self.roots.iter().map(|r| r.path().to_path_buf()).collect();
        let tree_state_toolbar = self.state.clone();
        let toolbar = h_flex()
            .id("file-tree-toolbar")
            .w_full()
            .h(px(crate::theme::PANEL_HEADER_ROW_H))
            .items_center()
            .justify_between()
            .gap_2()
            .px_2()
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(title),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_1()
                    .child({
                        let tree_state = tree_state_toolbar.clone();
                        let roots = toolbar_roots.clone();
                        Button::new("tree-new-file")
                            .ghost()
                            .cursor_pointer()
                            .small()
                            .icon(LucideIcon::FilePlus)
                            .tooltip("New File")
                            .on_click(move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                                let Some(parent) = toolbar_create_parent(&tree_state, &roots, &*cx)
                                else {
                                    return;
                                };
                                tree_state.update(cx, |state, cx| state.focus(window, cx));
                                window.dispatch_action(Box::new(NewFileIn(parent)), cx);
                            })
                    })
                    .child({
                        let tree_state = tree_state_toolbar;
                        let roots = toolbar_roots;
                        Button::new("tree-new-folder")
                            .ghost()
                            .cursor_pointer()
                            .small()
                            .icon(LucideIcon::FolderPlus)
                            .tooltip("New Folder")
                            .on_click(move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                                let Some(parent) = toolbar_create_parent(&tree_state, &roots, &*cx)
                                else {
                                    return;
                                };
                                tree_state.update(cx, |state, cx| state.focus(window, cx));
                                window.dispatch_action(Box::new(NewFolderIn(parent)), cx);
                            })
                    }),
            );

        // Fill the panel so right-click on empty space (below rows) can create
        // at the workspace root — single-root never shows a root row to target.
        let tree_state_blank = self.state.clone();
        let blank_drop_root = blank_create_root.clone();
        let tree_panel = div()
            .id("file-tree-panel")
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .overflow_hidden()
            .when_some(blank_drop_root, |panel, root| {
                let roots = blank_roots.clone();
                panel.on_drop(move |d: &TreeEntryDrag, window, cx| {
                    if d.is_root {
                        // Blank space below the rows → last root.
                        if reorder_allowed(&roots, &d.path, None) {
                            window.dispatch_action(
                                Box::new(ReorderRoot {
                                    folder: d.path.clone(),
                                    before: None,
                                }),
                                cx,
                            );
                        }
                    } else {
                        for from in d.paths.iter().filter(|p| move_allowed(p, &root)) {
                            window.dispatch_action(
                                Box::new(MovePath {
                                    from: from.clone(),
                                    to_dir: root.clone(),
                                }),
                                cx,
                            );
                        }
                    }
                })
            })
            .context_menu(move |menu, window, cx| {
                if blank_menu_blocked.replace(false) {
                    return menu;
                }
                let Some(root) = blank_create_root.clone() else {
                    return menu;
                };
                tree_state_blank.update(cx, |state, cx| state.focus(window, cx));
                menu.menu("New File", Box::new(NewFileIn(root.clone())))
                    .menu("New Folder", Box::new(NewFolderIn(root.clone())))
                    .separator()
                    .menu_with_disabled("Paste", Box::new(PastePath(root)), !can_paste)
            })
            .child(tree_el);

        v_flex()
            .id("file-tree")
            .size_full()
            .min_w_0()
            .bg(theme.sidebar)
            .text_color(theme.sidebar_foreground)
            .child(toolbar)
            .child(tree_panel)
            .into_any_element()
    }
}

/// A menu row with the tree's full-colour icon in front of the label.
fn icon_item(
    menu: PopupMenu,
    icon: &'static str,
    label: &'static str,
    action: Box<dyn Action>,
) -> PopupMenu {
    menu.menu_element_labelled(label, action, move |_, _| {
        h_flex()
            .gap_2()
            .items_center()
            .child(material_icon(icon, 16.))
            .child(label)
    })
}

/// The folder menu's creation entries. In a Java source root or a module they
/// become a **New ▸** submenu with the Java items; elsewhere just New File /
/// New Folder.
pub(crate) fn new_menu(
    menu: PopupMenu,
    dir: &Path,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let source = java_project::source_root_of(dir);
    let tool = java_project::module_tool(dir);
    if source.is_none() && tool.is_none() {
        let menu = icon_item(
            menu,
            "file",
            "New File",
            Box::new(NewFileIn(dir.to_path_buf())),
        );
        return icon_item(
            menu,
            "folder",
            "New Folder",
            Box::new(NewFolderIn(dir.to_path_buf())),
        )
        .separator();
    }
    let dir = dir.to_path_buf();
    let in_source = source.is_some();
    let in_tests = matches!(source, Some((_, DirRole::TestSource)));
    let spring = in_source && java_project::spring_context(&dir);
    let spring_module =
        tool == Some(ModuleTool::Maven) && java_project::can_add_spring_module(&dir);
    menu.submenu("New", window, cx, move |m, _, _| {
        let mut m = icon_item(m, "file", "File", Box::new(NewFileIn(dir.clone())));
        m = icon_item(m, "folder", "Folder", Box::new(NewFolderIn(dir.clone())));
        if in_source {
            m = m.separator();
            for kind in JavaKind::PLAIN {
                m = icon_item(
                    m,
                    kind.icon_name(),
                    kind.label(),
                    Box::new(NewJavaIn {
                        dir: dir.clone(),
                        kind,
                    }),
                );
            }
            if in_tests {
                m = icon_item(
                    m,
                    JavaKind::JunitTest.icon_name(),
                    JavaKind::JunitTest.label(),
                    Box::new(NewJavaIn {
                        dir: dir.clone(),
                        kind: JavaKind::JunitTest,
                    }),
                );
            }
            m = icon_item(
                m,
                "folder-packages",
                "Package",
                Box::new(NewPackageIn(dir.clone())),
            );
        }
        if spring && !in_tests {
            m = m.separator();
            for kind in JavaKind::SPRING {
                m = icon_item(
                    m,
                    kind.icon_name(),
                    kind.label(),
                    Box::new(NewJavaIn {
                        dir: dir.clone(),
                        kind,
                    }),
                );
            }
        }
        if let Some(tool) = tool {
            let (icon, label) = match tool {
                ModuleTool::Maven => ("maven", "Maven Module…"),
                ModuleTool::Gradle => ("gradle", "Gradle Module…"),
            };
            m = icon_item(
                m.separator(),
                icon,
                label,
                Box::new(NewModuleIn {
                    dir: dir.clone(),
                    spring: false,
                }),
            );
            if spring_module {
                m = icon_item(
                    m,
                    "maven",
                    "Spring Boot Module…",
                    Box::new(NewModuleIn {
                        dir: dir.clone(),
                        spring: true,
                    }),
                );
            }
        }
        m
    })
    .separator()
}

/// Java items on a file row: copy names, run `main`, pom actions.
pub(crate) fn java_file_items(menu: PopupMenu, path: &Path) -> PopupMenu {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let mut menu = menu;
    if path.extension().is_some_and(|e| e == "java") {
        let mut any = false;
        if crate::java_tasks::read_source(path).is_some_and(|t| crate::java_tasks::has_main(&t)) {
            menu = menu.menu("Run", Box::new(RunJavaFile(path.to_path_buf())));
            any = true;
        }
        if java_project::qualified_name(path).is_some() {
            menu = menu
                .menu(
                    "Copy Qualified Name",
                    Box::new(CopyQualifiedName(path.to_path_buf())),
                )
                .menu(
                    "Copy Path from Source Root",
                    Box::new(CopySourcePath(path.to_path_buf())),
                );
            any = true;
        }
        if any {
            menu = menu.separator();
        }
    } else if matches!(name, "pom.xml" | "build.gradle" | "build.gradle.kts") {
        menu = menu.menu("Reload Project", Box::new(ReloadJavaProject));
        if let Some(dir) = path.parent()
            && java_project::unlisted_maven_parent(dir).is_some()
        {
            menu = menu.menu(
                "Add as Maven Module",
                Box::new(AddAsModule(dir.to_path_buf())),
            );
        }
        menu = menu.separator();
    }
    menu
}

/// Parent dir for toolbar create: selected folder, parent of selected file,
/// else the first workspace root.
fn toolbar_create_parent(
    tree_state: &Entity<TreeState>,
    roots: &[PathBuf],
    cx: &App,
) -> Option<PathBuf> {
    if let Some(item) = tree_state.read(cx).selected_item() {
        let raw = item.id.as_ref();
        if !raw.contains(CREATING_SUFFIX) {
            let path = PathBuf::from(raw.strip_suffix(PLACEHOLDER_SUFFIX).unwrap_or(raw));
            if path.is_dir() {
                return Some(path);
            }
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                return Some(parent.to_path_buf());
            }
        }
    }
    roots.first().cloned()
}

fn to_tree_item(node: &FsNode, creating: Option<(&Path, bool)>) -> TreeItem {
    tree_item(node, creating, true)
}

/// `compact`: show a chain of single-directory folders as one row (the row
/// stands for the deepest folder). Workspace roots never compact.
fn tree_item(node: &FsNode, creating: Option<(&Path, bool)>, compact: bool) -> TreeItem {
    let (label, node) = match node {
        FsNode::Dir { .. } if compact => node.compact(),
        _ => (node.name().to_owned(), node),
    };
    let id = node.path().to_string_lossy().into_owned();
    match node {
        FsNode::File { .. } => TreeItem::new(id, label),
        FsNode::Dir {
            children,
            expanded,
            path,
            ..
        } => {
            let mut kids: Vec<TreeItem> = match children {
                Some(children) if !children.is_empty() => {
                    children.iter().map(|n| to_tree_item(n, creating)).collect()
                }
                // A child is required for the tree to treat this as an expandable folder.
                Some(_) => vec![placeholder(&id, "(empty)")],
                None => vec![placeholder(&id, "Loading…")],
            };
            if creating.is_some_and(|(p, _)| p == path.as_path()) {
                inject_creating_row(&mut kids, path, creating.unwrap().1);
            }
            TreeItem::new(id, label).children(kids).expanded(*expanded)
        }
    }
}

/// A workspace root as a top-level item; a root that no longer exists on disk
/// is shown disabled with a "(missing)" label.
fn to_root_item(root: &FsNode, creating: Option<(&Path, bool)>) -> TreeItem {
    if root.path().is_dir() {
        tree_item(root, creating, false)
    } else {
        TreeItem::new(
            root.path().to_string_lossy().into_owned(),
            format!("{} (missing)", root.name()),
        )
        .disabled(true)
    }
}

fn inject_creating_row(children: &mut Vec<TreeItem>, parent: &Path, is_folder: bool) {
    children.retain(|c| !c.id.ends_with(PLACEHOLDER_SUFFIX));
    let id = format!("{}{CREATING_SUFFIX}", parent.to_string_lossy());
    let label = if is_folder {
        "New Folder"
    } else {
        "untitled.txt"
    };
    children.insert(0, TreeItem::new(id, label.to_owned()));
}

fn placeholder(parent_id: &str, label: &str) -> TreeItem {
    TreeItem::new(format!("{parent_id}{PLACEHOLDER_SUFFIX}"), label.to_owned()).disabled(true)
}

/// Parents of `path` that lie under a workspace root (root included).
fn git_ancestors_in_roots(path: &Path, roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut cur = path.parent();
    while let Some(p) = cur {
        let in_workspace = roots.iter().any(|r| p == r.as_path() || p.starts_with(r));
        if !in_workspace {
            break;
        }
        out.push(p.to_path_buf());
        if roots.iter().any(|r| r == p) {
            break;
        }
        cur = p.parent();
    }
    out
}

/// Folder tint: conflict > modify/delete/rename > untracked.
fn rollup_git_status(letters: &[char]) -> Option<char> {
    if letters.contains(&'U') {
        Some('U')
    } else if letters
        .iter()
        .any(|&s| matches!(s, 'M' | 'A' | 'D' | 'R' | 'C'))
    {
        Some('M')
    } else if letters.contains(&'?') {
        Some('?')
    } else {
        None
    }
}

fn git_status_label_color(status: char, theme: &gpui_kit::component::Theme) -> Hsla {
    match status {
        'A' | '?' => theme.success,
        'D' | 'U' => theme.danger,
        _ => theme.warning,
    }
}
