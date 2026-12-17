use crate::TestSupportExt as _;
use gpui::StatefulInteractiveElement as _;
use std::{cell::RefCell, ops::Range, rc::Rc};

use gpui::{
    AnyElement, App, Bounds, Context, ElementId, Entity, EventEmitter, FocusHandle, Hsla,
    InteractiveElement, IntoElement, KeyBinding, MouseButton, ParentElement, Pixels, Point, Render,
    RenderOnce, SharedString, StyleRefinement, Styled, UniformListDecoration,
    UniformListScrollHandle, Window, div, prelude::FluentBuilder as _, px, uniform_list,
};

use crate::{
    actions::{Confirm, SelectDown, SelectLeft, SelectRight, SelectUp},
    styled::StyledExt as _,
};

const CONTEXT: &str = "Tree";

#[doc(hidden)]
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("up", SelectUp, Some(CONTEXT)),
        KeyBinding::new("down", SelectDown, Some(CONTEXT)),
        KeyBinding::new("left", SelectLeft, Some(CONTEXT)),
        KeyBinding::new("right", SelectRight, Some(CONTEXT)),
    ]);
}

#[doc(hidden)]
pub const fn key_context() -> &'static str {
    CONTEXT
}

struct TreeItemState {
    expanded: bool,
    disabled: bool,
}

/// A tree item with a stable id, display label, children, and shared state.
#[derive(Clone)]
pub struct TreeItem {
    pub id: SharedString,
    pub label: SharedString,
    pub children: Vec<TreeItem>,
    state: Rc<RefCell<TreeItemState>>,
}

/// A flat representation of a tree item with its depth.
#[derive(Clone)]
pub struct TreeEntry {
    item: TreeItem,
    depth: usize,
}

impl TreeEntry {
    pub fn new(item: TreeItem, depth: usize) -> Self {
        Self { item, depth }
    }

    #[inline]
    pub fn item(&self) -> &TreeItem {
        &self.item
    }

    #[inline]
    pub fn depth(&self) -> usize {
        self.depth
    }

    #[inline]
    pub fn is_root(&self) -> bool {
        self.depth == 0
    }

    #[inline]
    pub fn is_folder(&self) -> bool {
        self.item.is_folder()
    }

    #[inline]
    pub fn is_expanded(&self) -> bool {
        self.item.is_expanded()
    }

    #[inline]
    pub fn is_disabled(&self) -> bool {
        self.item.is_disabled()
    }
}

/// Event emitted by a tree when user-visible expansion state changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TreeEvent {
    Expanded(SharedString),
    Collapsed(SharedString),
}

impl TreeItem {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            children: Vec::new(),
            state: Rc::new(RefCell::new(TreeItemState {
                expanded: false,
                disabled: false,
            })),
        }
    }

    pub fn child(mut self, child: TreeItem) -> Self {
        self.children.push(child);
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = TreeItem>) -> Self {
        self.children.extend(children);
        self
    }

    pub fn expanded(self, expanded: bool) -> Self {
        self.state.borrow_mut().expanded = expanded;
        self
    }

    pub fn disabled(self, disabled: bool) -> Self {
        self.state.borrow_mut().disabled = disabled;
        self
    }

    #[inline]
    pub fn is_folder(&self) -> bool {
        !self.children.is_empty()
    }

    pub fn is_disabled(&self) -> bool {
        self.state.borrow().disabled
    }

    #[inline]
    pub fn is_expanded(&self) -> bool {
        self.state.borrow().expanded
    }

    /// Returns the target's ancestors from nearest parent to root.
    pub fn ancestors(&self, target_id: &SharedString) -> Option<Vec<TreeItem>> {
        self.ancestor_refs(target_id)
            .map(|path| path.into_iter().cloned().collect())
    }

    /// Like [`Self::ancestors`], but borrows the ancestors instead of
    /// deep-cloning each one's subtree.
    fn ancestor_refs(&self, target_id: &SharedString) -> Option<Vec<&TreeItem>> {
        if self.id == *target_id {
            return Some(Vec::new());
        }

        for child in &self.children {
            if let Some(mut path) = child.ancestor_refs(target_id) {
                path.push(self);
                return Some(path);
            }
        }

        None
    }
}

/// The interaction state supplied while rendering a visible tree entry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TreeEntryState {
    selected: bool,
    right_clicked: bool,
}

impl TreeEntryState {
    #[inline]
    pub fn is_selected(self) -> bool {
        self.selected
    }

    #[inline]
    pub fn is_right_clicked(self) -> bool {
        self.right_clicked
    }
}

type RenderItem = dyn Fn(usize, &TreeEntry, TreeEntryState, &mut Window, &mut App) -> AnyElement;

/// Behavior and interaction state for a virtualized tree.
pub struct TreeState {
    focus_handle: FocusHandle,
    entries: Vec<TreeEntry>,
    scroll_handle: UniformListScrollHandle,
    selected_ix: Option<usize>,
    right_clicked_ix: Option<usize>,
    render_item: Rc<RenderItem>,
    list_style: StyleRefinement,
    /// Pinned-folder style + separator colour; `None` turns sticky folders off.
    sticky: Option<(StyleRefinement, Hsla)>,
}

impl EventEmitter<TreeEvent> for TreeState {}

impl TreeState {
    pub fn new(cx: &mut App) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            entries: Vec::new(),
            scroll_handle: UniformListScrollHandle::default(),
            selected_ix: None,
            right_clicked_ix: None,
            render_item: Rc::new(|_, _, _, _, _| div().into_any_element()),
            list_style: StyleRefinement::default(),
            sticky: None,
        }
    }

    pub fn items(mut self, items: impl Into<Vec<TreeItem>>) -> Self {
        self.replace_items(items.into());
        self
    }

    pub fn set_items(&mut self, items: impl Into<Vec<TreeItem>>, cx: &mut Context<Self>) {
        self.replace_items(items.into());
        self.selected_ix = None;
        self.right_clicked_ix = None;
        cx.notify();
    }

    pub fn selected_index(&self) -> Option<usize> {
        self.selected_ix
    }

    pub fn set_selected_index(&mut self, ix: Option<usize>, cx: &mut Context<Self>) {
        self.selected_ix = ix;
        cx.notify();
    }

    pub fn set_selected_item(&mut self, item: Option<&TreeItem>, cx: &mut Context<Self>) {
        if let Some(item) = item {
            self.selected_ix = self.index_of(&item.id);
            if self.selected_ix.is_none() {
                self.expand_ancestors(item.id.clone(), cx);
                self.selected_ix = self.index_of(&item.id);
            }
        } else {
            self.selected_ix = None;
        }
        cx.notify();
    }

    pub fn selected_item(&self) -> Option<&TreeItem> {
        self.selected_ix
            .and_then(|ix| self.entries.get(ix).map(TreeEntry::item))
    }

    pub fn selected_entry(&self) -> Option<&TreeEntry> {
        self.selected_ix.and_then(|ix| self.entries.get(ix))
    }

    pub fn entry(&self, ix: usize) -> Option<&TreeEntry> {
        self.entries.get(ix)
    }

    pub fn scroll_handle(&self) -> &UniformListScrollHandle {
        &self.scroll_handle
    }

    pub fn scroll_to_item(&mut self, ix: usize, strategy: gpui::ScrollStrategy) {
        self.scroll_handle.scroll_to_item(ix, strategy);
    }

    pub fn index_of(&self, id: &SharedString) -> Option<usize> {
        self.entries.iter().position(|entry| &entry.item.id == id)
    }

    pub fn reveal_item(
        &mut self,
        id: &SharedString,
        strategy: gpui::ScrollStrategy,
        cx: &mut Context<Self>,
    ) {
        self.expand_ancestors(id.clone(), cx);
        if let Some(ix) = self.index_of(id) {
            self.scroll_to_item(ix, strategy);
        }
    }

    pub fn focus(&mut self, window: &mut Window, cx: &mut App) {
        self.focus_handle.focus(window, cx);
    }

    fn replace_items(&mut self, items: Vec<TreeItem>) {
        self.entries.clear();
        for item in items {
            self.push_root(item);
        }
    }

    fn expand_ancestors(&mut self, target_id: SharedString, cx: &mut Context<Self>) {
        // Entries are in depth-first order, so the root containing the target
        // precedes every descendant entry whose subtree could also contain it.
        let ancestors = self
            .entries
            .iter()
            .filter(|entry| entry.is_root())
            .find_map(|entry| entry.item.ancestor_refs(&target_id))
            .unwrap_or_default();

        if ancestors.is_empty() {
            return;
        }

        for ancestor in ancestors.into_iter().rev() {
            if !ancestor.is_expanded() {
                ancestor.state.borrow_mut().expanded = true;
                cx.emit(TreeEvent::Expanded(ancestor.id.clone()));
            }
        }
        self.rebuild_entries();
    }

    /// Moves an owned root item into the entries, flattening its visible
    /// descendants by reference so the root's subtree is not cloned.
    fn push_root(&mut self, mut item: TreeItem) {
        let children = if item.is_expanded() {
            std::mem::take(&mut item.children)
        } else {
            Vec::new()
        };

        let ix = self.entries.len();
        self.entries.push(TreeEntry::new(item, 0));
        if !children.is_empty() {
            for child in &children {
                self.add_entry(child, 1);
            }
            self.entries[ix].item.children = children;
        }
    }

    fn add_entry(&mut self, item: &TreeItem, depth: usize) {
        self.entries.push(TreeEntry::new(item.clone(), depth));
        if item.is_expanded() {
            for child in &item.children {
                self.add_entry(child, depth + 1);
            }
        }
    }

    fn toggle_expand(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(entry) = self.entries.get(ix) else {
            return;
        };
        if !entry.is_folder() {
            return;
        }

        let expanded = !entry.is_expanded();
        let id = entry.item.id.clone();
        entry.item.state.borrow_mut().expanded = expanded;
        cx.emit(if expanded {
            TreeEvent::Expanded(id)
        } else {
            TreeEvent::Collapsed(id)
        });
        self.right_clicked_ix = None;
        self.rebuild_entries();
    }

    fn rebuild_entries(&mut self) {
        let roots = std::mem::take(&mut self.entries)
            .into_iter()
            .filter(TreeEntry::is_root)
            .map(|entry| entry.item)
            .collect::<Vec<_>>();
        self.replace_items(roots);
    }

    fn on_action_confirm(&mut self, _: &Confirm, _: &mut Window, cx: &mut Context<Self>) {
        if self
            .selected_ix
            .and_then(|ix| self.entries.get(ix).map(|entry| (ix, entry.is_folder())))
            .is_some_and(|(ix, is_folder)| {
                if is_folder {
                    self.toggle_expand(ix, cx);
                }
                is_folder
            })
        {
            cx.notify();
        }
    }

    fn on_action_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.selected_ix
            && self
                .entries
                .get(ix)
                .is_some_and(|entry| entry.is_folder() && entry.is_expanded())
        {
            self.toggle_expand(ix, cx);
            cx.notify();
        }
    }

    fn on_action_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.selected_ix
            && self
                .entries
                .get(ix)
                .is_some_and(|entry| entry.is_folder() && !entry.is_expanded())
        {
            self.toggle_expand(ix, cx);
            cx.notify();
        }
    }

    fn on_action_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        let mut ix = self.selected_ix.unwrap_or(0);
        ix = ix
            .checked_sub(1)
            .unwrap_or_else(|| self.entries.len().saturating_sub(1));
        self.selected_ix = Some(ix);
        self.scroll_handle
            .scroll_to_item(ix, gpui::ScrollStrategy::Top);
        cx.notify();
    }

    fn on_action_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        let mut ix = self.selected_ix.unwrap_or(0);
        ix = if ix + 1 < self.entries.len() {
            ix + 1
        } else {
            0
        };
        self.selected_ix = Some(ix);
        self.scroll_handle
            .scroll_to_item(ix, gpui::ScrollStrategy::Bottom);
        cx.notify();
    }

    fn on_entry_click(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.selected_ix = Some(ix);
        self.toggle_expand(ix, cx);
        cx.notify();
    }
}

impl Render for TreeState {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let render_item = self.render_item.clone();
        let sticky = self.sticky.is_some().then(|| StickyFolders {
            state: cx.entity(),
        });
        uniform_list("entries", self.entries.len(), {
            cx.processor(move |state, visible_range: Range<usize>, window, cx| {
                visible_range
                    .map(|ix| {
                        let entry = &state.entries[ix];
                        let entry_state = TreeEntryState {
                            selected: Some(ix) == state.selected_ix,
                            right_clicked: Some(ix) == state.right_clicked_ix,
                        };
                        div()
                            .id(ix)
                            .test_support()
                            .role(gpui::Role::TreeItem)
                            .aria_label(entry.item().label.clone())
                            .aria_selected(entry_state.selected)
                            .when(entry.is_folder(), |this| {
                                this.aria_expanded(entry.is_expanded())
                            })
                            .child((render_item)(ix, entry, entry_state, window, cx))
                            .when(!entry.is_disabled(), |this| {
                                this.on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |state, _, _, cx| {
                                        state.on_entry_click(ix, cx);
                                    }),
                                )
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(move |state, _, _, cx| {
                                        state.right_clicked_ix = Some(ix);
                                        cx.notify();
                                    }),
                                )
                            })
                    })
                    .collect()
            })
        })
        .track_scroll(&self.scroll_handle)
        .refine_style(&self.list_style)
        .when_some(sticky, |list, sticky| list.with_decoration(sticky))
    }
}

/// Max pinned folder rows.
const STICKY_MAX: usize = 8;

/// The folder rows to pin over the top of the list: `(entry index, y from the
/// viewport top)`, shallowest first. `rows` is `(depth, is_expanded_folder)` per
/// entry; `scroll_y` is the (≤ 0) list offset. A folder is pinned while its own
/// row is scrolled above its slot, and is pushed up by the first row after its
/// subtree.
fn sticky_rows(rows: &[(usize, bool)], scroll_y: f32, h: f32, viewport_h: f32) -> Vec<(usize, f32)> {
    let mut out = Vec::new();
    if rows.is_empty() || h <= 0. {
        return out;
    }
    let cap = STICKY_MAX.min((viewport_h / h) as usize / 2);
    let first = (-scroll_y / h).floor().max(0.) as usize;
    for k in 0..cap {
        let row = (first + k).min(rows.len() - 1);
        let (depth, expanded) = rows[row];
        let folder = if depth == k && expanded {
            row
        } else if depth > k {
            match rows[..row].iter().rposition(|&(d, _)| d == k) {
                Some(ix) => ix,
                None => break,
            }
        } else {
            break;
        };
        let slot = k as f32 * h;
        if folder as f32 * h + scroll_y >= slot {
            break;
        }
        // First row after the subtree, looking only as far as it can matter.
        let window = row + cap + 2;
        let after = rows[folder + 1..rows.len().min(window)]
            .iter()
            .position(|&(d, _)| d <= k)
            .map(|n| folder + 1 + n);
        let y = match after {
            Some(after) => slot.min((after as f32 - 1.) * h + scroll_y),
            None => slot,
        };
        out.push((folder, y));
    }
    out
}

struct StickyFolders {
    state: Entity<TreeState>,
}

impl UniformListDecoration for StickyFolders {
    fn compute(
        &self,
        _visible_range: Range<usize>,
        bounds: Bounds<Pixels>,
        scroll_offset: Point<Pixels>,
        item_height: Pixels,
        _item_count: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let root = div().relative().w(bounds.size.width).h(bounds.size.height);
        let state = self.state.clone();
        state.update(cx, |this, cx| {
            let Some((style, separator)) = this.sticky.clone() else {
                return root.into_any_element();
            };
            let rows: Vec<(usize, bool)> = this
                .entries
                .iter()
                .map(|e| (e.depth(), e.is_folder() && e.is_expanded()))
                .collect();
            let pinned = sticky_rows(
                &rows,
                f32::from(scroll_offset.y),
                f32::from(item_height),
                f32::from(bounds.size.height),
            );
            let render_item = this.render_item.clone();
            let last = pinned.len().saturating_sub(1);
            let mut root = root;
            // Deepest first, so shallower rows paint over a row pushed under them.
            for (n, (ix, y)) in pinned.into_iter().enumerate().rev() {
                let entry = &this.entries[ix];
                let entry_state = TreeEntryState {
                    selected: Some(ix) == this.selected_ix,
                    right_clicked: Some(ix) == this.right_clicked_ix,
                };
                let row = (render_item)(ix, entry, entry_state, window, cx);
                let state = self.state.clone();
                root = root.child(
                    div()
                        .absolute()
                        .top(px(y) - scroll_offset.y)
                        .left_0()
                        .w_full()
                        .h(item_height)
                        .refine_style(&style)
                        .block_mouse_except_scroll()
                        // Capture phase: the row's own press handler would
                        // otherwise toggle the folder. Jump to it instead.
                        .capture_any_mouse_down(move |ev, _, cx| {
                            if ev.button != MouseButton::Left {
                                return;
                            }
                            cx.stop_propagation();
                            state.update(cx, |this, cx| {
                                this.selected_ix = Some(ix);
                                this.scroll_handle
                                    .scroll_to_item(ix, gpui::ScrollStrategy::Top);
                                cx.notify();
                            });
                        })
                        .child(row)
                        .when(n == last, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .bottom_0()
                                    .left_0()
                                    .right_0()
                                    .h(px(1.))
                                    .bg(separator),
                            )
                        }),
                );
            }
            root.into_any_element()
        })
    }
}

/// An unstyled, virtualized tree element.
#[derive(IntoElement)]
pub struct Tree {
    id: ElementId,
    state: Entity<TreeState>,
    style: StyleRefinement,
    list_style: StyleRefinement,
    render_item: Rc<RenderItem>,
    sticky: Option<(StyleRefinement, Hsla)>,
}

impl Tree {
    pub fn new(state: &Entity<TreeState>) -> Self {
        Self {
            id: ElementId::Name(format!("tree-{}", state.entity_id()).into()),
            state: state.clone(),
            style: StyleRefinement::default(),
            list_style: StyleRefinement::default(),
            render_item: Rc::new(|_, _, _, _, _| div().into_any_element()),
            sticky: None,
        }
    }

    /// Pins the expanded ancestor folders of the top visible row over the list.
    /// `style` should be opaque; `separator` is the line under the last pinned row.
    pub fn sticky(mut self, style: StyleRefinement, separator: Hsla) -> Self {
        self.sticky = Some((style, separator));
        self
    }

    /// Supplies the application-owned content for each visible entry.
    pub fn item<R>(mut self, render_item: R) -> Self
    where
        R: Fn(usize, &TreeEntry, TreeEntryState, &mut Window, &mut App) -> AnyElement + 'static,
    {
        self.render_item = Rc::new(render_item);
        self
    }

    /// Applies caller-owned presentation to the internal virtual list.
    pub fn list_style(mut self, style: StyleRefinement) -> Self {
        self.list_style = style;
        self
    }
}

impl Styled for Tree {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Tree {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus_handle = self.state.read(cx).focus_handle.clone();
        self.state.update(cx, |state, _| {
            state.render_item = self.render_item;
            state.list_style = self.list_style;
            state.sticky = self.sticky;
        });

        div()
            .id(self.id)
            .test_support()
            .role(gpui::Role::Tree)
            .key_context(CONTEXT)
            .track_focus(&focus_handle)
            .on_action(window.listener_for(&self.state, TreeState::on_action_confirm))
            .on_action(window.listener_for(&self.state, TreeState::on_action_left))
            .on_action(window.listener_for(&self.state, TreeState::on_action_right))
            .on_action(window.listener_for(&self.state, TreeState::on_action_up))
            .on_action(window.listener_for(&self.state, TreeState::on_action_down))
            .child(self.state)
            .refine_style(&self.style)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext as _, Subscription};

    struct EventCollector {
        events: Rc<RefCell<Vec<TreeEvent>>>,
        _subscription: Subscription,
    }

    impl EventCollector {
        fn new(state: &Entity<TreeState>, cx: &mut Context<Self>) -> Self {
            let events = Rc::new(RefCell::new(Vec::new()));
            let captured = events.clone();
            let subscription = cx.subscribe(state, move |_, _, event, _| {
                captured.borrow_mut().push(event.clone());
            });
            Self {
                events,
                _subscription: subscription,
            }
        }
    }

    impl Render for EventCollector {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    #[test]
    fn clones_share_state_and_ancestors_keep_nearest_first_order() {
        let leaf = TreeItem::new("leaf", "Leaf");
        let branch = TreeItem::new("branch", "Branch").child(leaf.clone());
        let root = TreeItem::new("root", "Root").child(branch.clone());

        leaf.clone().disabled(true).expanded(true);
        assert!(leaf.is_disabled());
        assert!(leaf.is_expanded());

        let ancestors = root.ancestors(&"leaf".into()).unwrap();
        assert_eq!(
            ancestors
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            vec!["branch", "root"]
        );
    }

    /// `a/b/c/{f0..f9}` then `z` at the root.
    fn deep_rows() -> Vec<(usize, bool)> {
        let mut rows = vec![(0, true), (1, true), (2, true)];
        rows.extend((0..10).map(|_| (3, false)));
        rows.push((0, false));
        rows
    }

    #[test]
    fn sticky_rows_none_at_top_and_chain_when_scrolled() {
        let rows = deep_rows();
        assert!(sticky_rows(&rows, 0., 20., 400.).is_empty());
        // Scrolled so f4 (row 7) is on top: a, b, c pinned in slots 0..3.
        assert_eq!(
            sticky_rows(&rows, -7. * 20., 20., 400.),
            vec![(0, 0.), (1, 20.), (2, 40.)]
        );
    }

    #[test]
    fn sticky_rows_pushed_up_by_end_of_subtree() {
        let rows = deep_rows();
        // Top row f8 (row 11), 10px in: `z` follows f9, so `b` (and `c`'s slot)
        // gives way to the end of its subtree; `a` has not moved yet.
        assert_eq!(
            sticky_rows(&rows, -230., 20., 400.),
            vec![(0, 0.), (1, 10.)]
        );
        // Top row f9 (row 12), 10px in: `a` is pushed up too, and `z` takes slot 1.
        assert_eq!(sticky_rows(&rows, -250., 20., 400.), vec![(0, -10.)]);
    }

    #[test]
    fn sticky_rows_capped_to_half_the_viewport() {
        let rows = deep_rows();
        // 3 visible rows → at most 1 pinned.
        assert_eq!(sticky_rows(&rows, -7. * 20., 20., 60.).len(), 1);
    }

    struct Host {
        state: Entity<TreeState>,
        rendered: Rc<RefCell<Vec<usize>>>,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let rendered = self.rendered.clone();
            div().size_full().child(
                Tree::new(&self.state)
                    .item(move |ix, _, _, _, _| {
                        rendered.borrow_mut().push(ix);
                        div().h(px(20.)).w_full().into_any_element()
                    })
                    .sticky(StyleRefinement::default(), gpui::black())
                    .list_style(StyleRefinement::default().size_full())
                    .size_full(),
            )
        }
    }

    #[gpui::test]
    fn sticky_folders_render_pinned_ancestors_and_click_jumps(cx: &mut gpui::TestAppContext) {
        // a/b/c/f0..f99, all expanded.
        let mut c = TreeItem::new("a/b/c", "c").expanded(true);
        for n in 0..100 {
            c = c.child(TreeItem::new(format!("a/b/c/f{n}"), format!("f{n}")));
        }
        let b = TreeItem::new("a/b", "b").expanded(true).child(c);
        let a = TreeItem::new("a", "a").expanded(true).child(b);
        let state = cx.new(|cx| TreeState::new(cx).items(vec![a]));
        let rendered = Rc::new(RefCell::new(Vec::new()));
        let (_host, cx) = cx.add_window_view(|_, _| Host {
            state: state.clone(),
            rendered: rendered.clone(),
        });
        cx.run_until_parked();
        assert!(rendered.borrow().contains(&5), "first screen renders rows");
        assert!(
            !rendered.borrow().iter().any(|&ix| ix > 80),
            "nothing far below at the top"
        );

        // Scroll 50 rows down: only f-rows are in view, a/b/c exist only as pins.
        state.update(cx, |state, _| {
            state
                .scroll_handle
                .0
                .borrow()
                .base_handle
                .set_offset(gpui::point(px(0.), px(-50. * 20.)));
        });
        rendered.borrow_mut().clear();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        let got = rendered.borrow().clone();
        for pinned in [0, 1, 2] {
            assert!(got.contains(&pinned), "row {pinned} pinned, got {got:?}");
        }

        // Clicking the pinned `b` (second slot, y 20..40) selects it and
        // scrolls it to the top rather than toggling it.
        cx.simulate_mouse_down(
            gpui::point(px(30.), px(30.)),
            MouseButton::Left,
            gpui::Modifiers::none(),
        );
        cx.run_until_parked();
        state.read_with(cx, |state, _| {
            assert_eq!(state.selected_index(), Some(1));
            assert!(state.entries[1].is_expanded(), "click must not collapse");
        });
    }

    #[gpui::test]
    fn state_flattens_expanded_items_and_resets_selection(cx: &mut gpui::TestAppContext) {
        let items = vec![
            TreeItem::new("src", "src")
                .expanded(true)
                .child(TreeItem::new("src/lib.rs", "lib.rs")),
            TreeItem::new("README.md", "README.md"),
        ];
        let state = cx.new(|cx| TreeState::new(cx).items(items));

        state.update(cx, |state, cx| {
            assert_eq!(state.entries.len(), 3);
            assert_eq!(state.entries[1].depth(), 1);
            state.set_selected_index(Some(1), cx);
            state.set_items(vec![TreeItem::new("Cargo.toml", "Cargo.toml")], cx);
            assert_eq!(state.selected_index(), None);
            assert_eq!(state.entries.len(), 1);
        });
    }

    #[gpui::test]
    fn selecting_hidden_item_expands_its_ancestors(cx: &mut gpui::TestAppContext) {
        let target = TreeItem::new("src/ui/tree.rs", "tree.rs");
        let root =
            TreeItem::new("src", "src").child(TreeItem::new("src/ui", "ui").child(target.clone()));
        let state = cx.new(|cx| TreeState::new(cx).items(vec![root]));

        state.update(cx, |state, cx| {
            state.set_selected_item(Some(&target), cx);
            assert_eq!(state.entries.len(), 3);
            assert_eq!(
                state.selected_item().map(|item| item.id.as_str()),
                Some("src/ui/tree.rs")
            );
        });
    }

    #[gpui::test]
    fn revealing_item_under_later_root_keeps_other_subtrees(cx: &mut gpui::TestAppContext) {
        let guide = TreeItem::new("docs/guide", "guide").child(TreeItem::new("docs/guide/a", "a"));
        let docs = TreeItem::new("docs", "docs").expanded(true).child(guide);
        let ui = TreeItem::new("src/ui", "ui").child(TreeItem::new("src/ui/tree.rs", "tree.rs"));
        let src = TreeItem::new("src", "src").child(ui);
        let state = cx.new(|cx| TreeState::new(cx).items(vec![docs, src]));

        state.update(cx, |state, cx| {
            assert_eq!(state.entries.len(), 3);
            state.reveal_item(&"src/ui/tree.rs".into(), gpui::ScrollStrategy::Top, cx);
            assert_eq!(
                state
                    .entries
                    .iter()
                    .map(|entry| (entry.item().id.as_str(), entry.depth()))
                    .collect::<Vec<_>>(),
                vec![
                    ("docs", 0),
                    ("docs/guide", 1),
                    ("src", 0),
                    ("src/ui", 1),
                    ("src/ui/tree.rs", 2),
                ]
            );
            assert!(state.entries[0].is_folder());
            assert_eq!(state.entries[0].item().children.len(), 1);

            state.toggle_expand(1, cx);
            assert_eq!(state.index_of(&"docs/guide/a".into()), Some(2));
        });
    }

    #[gpui::test]
    fn toggling_folder_rebuilds_visible_entries(cx: &mut gpui::TestAppContext) {
        let root = TreeItem::new("src", "src").child(TreeItem::new("src/lib.rs", "lib.rs"));
        let state = cx.new(|cx| TreeState::new(cx).items(vec![root]));

        state.update(cx, |state, cx| {
            state.toggle_expand(0, cx);
            assert_eq!(state.entries.len(), 2);
            state.toggle_expand(0, cx);
            assert_eq!(state.entries.len(), 1);
        });
    }

    #[gpui::test]
    fn expansion_events_preserve_ids_and_set_items_stays_silent(cx: &mut gpui::TestAppContext) {
        let root = TreeItem::new("src", "src").child(TreeItem::new("src/lib.rs", "lib.rs"));
        let state = cx.new(|cx| TreeState::new(cx).items(vec![root]));
        let collector = cx.new(|cx| EventCollector::new(&state, cx));

        state.update(cx, |state, cx| {
            state.toggle_expand(0, cx);
            state.toggle_expand(0, cx);
            state.set_items(vec![TreeItem::new("README.md", "README.md")], cx);
        });

        let events = collector.read_with(cx, |collector, _| collector.events.borrow().clone());
        assert_eq!(
            events,
            vec![
                TreeEvent::Expanded("src".into()),
                TreeEvent::Collapsed("src".into()),
            ]
        );
    }
}
