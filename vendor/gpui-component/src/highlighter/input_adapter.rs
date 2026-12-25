use std::{
    cell::RefCell,
    ops::Range,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use gpui::{HighlightStyle, SharedString, Task};
use gpui_base::input::{
    EditorState, FoldRange, HighlightStyleResolver, InputEdit as BaseInputEdit, InputHighlighter,
    InputHighlighterFactory,
};
use ropey::Rope;
use tree_sitter::{InputEdit, ParseOptions, Point};

use super::{LanguageRegistry, SyntaxHighlighter, highlighter::parse_input_bytes};

pub(crate) fn input_highlighter_factory() -> InputHighlighterFactory {
    Rc::new(|language| {
        LanguageRegistry::singleton().has_parser(language).then(|| {
            Box::new(TreeSitterInputHighlighter::new(language)) as Box<dyn InputHighlighter>
        })
    })
}

const SYNC_PARSE_TIMEOUT: Duration = Duration::from_millis(2);
const SYNC_PARSE_MAX_BYTES: usize = 256 * 1024;
const PARSE_DEBOUNCE: Duration = Duration::from_millis(150);
/// Larger buffers are shown without highlighting. Parsing them takes many times
/// their size in memory (a 20 MB SQL dump peaked at 2 GB).
pub const MAX_HIGHLIGHT_BYTES: usize = 1024 * 1024;

struct TreeSitterInputHighlighter {
    inner: Rc<RefCell<SyntaxHighlighter>>,
    parse_task: Rc<RefCell<Option<Task<()>>>>,
    /// The text is over [`MAX_HIGHLIGHT_BYTES`]: there is no tree to edit.
    suspended: bool,
}

impl TreeSitterInputHighlighter {
    fn new(language: &str) -> Self {
        Self {
            inner: Rc::new(RefCell::new(SyntaxHighlighter::new(language))),
            parse_task: Rc::new(RefCell::new(None)),
            suspended: false,
        }
    }

    /// Stop parsing a text over the cap: cancel the pending parse and drop the
    /// tree with its folds. Returns `false` when the text is within the cap.
    fn suspend_if_too_large(
        &mut self,
        text: &Rope,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<EditorState>,
    ) -> bool {
        if text.len() <= MAX_HIGHLIGHT_BYTES {
            return false;
        }
        if !self.suspended {
            self.suspended = true;
            self.parse_task.borrow_mut().take();
            let language = self.inner.borrow().language().clone();
            *self.inner.borrow_mut() = SyntaxHighlighter::new(&language);
            // The editor is mid-update here, so clear its folds afterwards.
            let editor = cx.entity();
            window.defer(cx, move |_, cx| {
                editor.update(cx, |state, cx| {
                    state.apply_highlighter_fold_candidates(Vec::new(), cx);
                });
            });
        }
        true
    }

    /// Settle after the edits reached the tree: drop a pending background
    /// parse when the synchronous one `completed`, or schedule one for `text`.
    fn finish_update(
        &mut self,
        completed: bool,
        text: &Rope,
        folding: bool,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<EditorState>,
    ) {
        if completed {
            self.parse_task.borrow_mut().take();
            return;
        }

        let highlighter = self.inner.clone();
        let parse_task = self.parse_task.clone();
        let language = highlighter.borrow().language().clone();
        let old_tree = highlighter.borrow().tree().cloned();
        let injection_data = highlighter.borrow().injection_parse_data();
        let text = text.clone();
        let text_for_apply = text.clone();
        let cancel = Arc::new(AtomicBool::new(false));

        let task = cx.spawn_in(window, async move |entity, cx| {
            struct CancelOnDrop(Arc<AtomicBool>);
            impl Drop for CancelOnDrop {
                fn drop(&mut self) {
                    self.0.store(true, Ordering::Relaxed);
                }
            }
            let _cancel_guard = CancelOnDrop(cancel.clone());
            cx.background_executor().timer(PARSE_DEBOUNCE).await;

            let parse_cancel = cancel.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let (mut parser, grammar) =
                        LanguageRegistry::singleton().parser(&language).ok()?;
                    parser.set_language(&grammar).ok()?;
                    let mut progress = |_: &tree_sitter::ParseState| {
                        if parse_cancel.load(Ordering::Relaxed) {
                            std::ops::ControlFlow::Break(())
                        } else {
                            std::ops::ControlFlow::Continue(())
                        }
                    };
                    let options = ParseOptions::new().progress_callback(&mut progress);
                    let tree = parser.parse_with_options(
                        &mut |offset, _| parse_input_bytes(&text, offset),
                        old_tree.as_ref(),
                        Some(options),
                    )?;
                    if parse_cancel.load(Ordering::Relaxed) {
                        return None;
                    }
                    let injections = injection_data.map_or_else(Default::default, |data| {
                        SyntaxHighlighter::compute_injection_layers(data, &tree, &text)
                    });
                    let folds = if folding {
                        extract_fold_ranges(&tree)
                    } else {
                        Vec::new()
                    };
                    Some((tree, injections, folds))
                })
                .await;

            if let Some((tree, injections, folds)) = result {
                highlighter
                    .borrow_mut()
                    .apply_background_tree(tree, &text_for_apply, injections);
                let _ = entity.update(cx, |state, cx| {
                    state.apply_highlighter_fold_candidates(folds, cx);
                });
            }
        });
        parse_task.borrow_mut().replace(task);
    }
}

impl SyntaxHighlighter {
    pub(crate) fn update_input(
        &mut self,
        edit: Option<BaseInputEdit>,
        text: &Rope,
        timeout: Option<Duration>,
    ) -> bool {
        self.update(edit.map(to_tree_sitter_edit), text, timeout)
    }
}

impl InputHighlighter for TreeSitterInputHighlighter {
    fn language(&self) -> SharedString {
        self.inner.borrow().language().clone()
    }

    fn update(
        &mut self,
        edit: Option<BaseInputEdit>,
        text: &Rope,
        folding: bool,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<EditorState>,
    ) {
        if self.suspend_if_too_large(text, window, cx) {
            return;
        }
        // Coming back under the cap there is no tree: parse from scratch.
        let edit = (!std::mem::take(&mut self.suspended))
            .then(|| edit.map(to_tree_sitter_edit))
            .flatten();
        let completed = {
            let mut highlighter = self.inner.borrow_mut();
            if text.len() > SYNC_PARSE_MAX_BYTES {
                highlighter.edit_tree(edit, text);
                false
            } else {
                highlighter.update(edit, text, Some(SYNC_PARSE_TIMEOUT))
            }
        };
        self.finish_update(completed, text, folding, window, cx);
    }

    fn update_batch(
        &mut self,
        edits: &[(BaseInputEdit, Rope)],
        folding: bool,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<EditorState>,
    ) {
        let Some((_, text)) = edits.last() else {
            return;
        };
        if self.suspend_if_too_large(text, window, cx) {
            return;
        }
        let edits: Vec<InputEdit> = if std::mem::take(&mut self.suspended) {
            Vec::new()
        } else {
            edits
                .iter()
                .map(|(edit, _)| to_tree_sitter_edit(*edit))
                .collect()
        };
        let completed = {
            let mut highlighter = self.inner.borrow_mut();
            if text.len() > SYNC_PARSE_MAX_BYTES {
                if edits.is_empty() {
                    highlighter.edit_tree(None, text);
                }
                for edit in edits {
                    highlighter.edit_tree(Some(edit), text);
                }
                false
            } else {
                highlighter.update_edits(&edits, text, Some(SYNC_PARSE_TIMEOUT))
            }
        };
        self.finish_update(completed, text, folding, window, cx);
    }

    fn styles(
        &self,
        range: &Range<usize>,
        resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        self.inner.borrow().styles(range, resolver)
    }
    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        self.inner
            .borrow()
            .tree()
            .map(extract_fold_ranges)
            .unwrap_or_default()
    }

    fn fold_ranges_for_edit(&self, range: Range<usize>, _: &Rope) -> Vec<FoldRange> {
        self.inner
            .borrow()
            .tree()
            .map(|tree| extract_fold_ranges_in_range(tree, range))
            .unwrap_or_default()
    }
}

fn to_tree_sitter_edit(edit: BaseInputEdit) -> InputEdit {
    InputEdit {
        start_byte: edit.start_byte,
        old_end_byte: edit.old_end_byte,
        new_end_byte: edit.new_end_byte,
        start_position: Point::new(edit.start_position.row, edit.start_position.column),
        old_end_position: Point::new(edit.old_end_position.row, edit.old_end_position.column),
        new_end_position: Point::new(edit.new_end_position.row, edit.new_end_position.column),
    }
}

fn extract_fold_ranges(tree: &tree_sitter::Tree) -> Vec<FoldRange> {
    extract_fold_ranges_in_range(tree, 0..usize::MAX)
}

fn extract_fold_ranges_in_range(
    tree: &tree_sitter::Tree,
    byte_range: Range<usize>,
) -> Vec<FoldRange> {
    fn collect(node: tree_sitter::Node, bytes: &Range<usize>, ranges: &mut Vec<FoldRange>) {
        if node.end_byte() <= bytes.start || node.start_byte() >= bytes.end {
            return;
        }
        let start = node.start_position().row;
        let end = node.end_position().row;
        if end.saturating_sub(start) < 2 {
            return;
        }
        ranges.push(FoldRange::new(start, end));
        let mut cursor = node.walk();
        for child in node.named_children(&mut cursor) {
            collect(child, bytes, ranges);
        }
    }

    let root = tree.root_node();
    let mut ranges = Vec::new();
    let mut cursor = root.walk();
    for child in root.named_children(&mut cursor) {
        collect(child, &byte_range, &mut ranges);
    }
    ranges.sort_by_key(|range| range.start_line);
    ranges.dedup_by_key(|range| range.start_line);
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext as _, TestAppContext, VisualTestContext};

    /// A JSON array of about `len` bytes, one item per line.
    fn json(len: usize) -> Rope {
        let item = "{\"name\": \"value\", \"n\": 12345},\n";
        Rope::from_str(&format!("[\n{}0\n]\n", item.repeat(len / item.len())))
    }

    /// Feeds `text` to the highlighter as an editor would and lets any
    /// background parse finish.
    fn feed(
        highlighter: &mut TreeSitterInputHighlighter,
        state: &gpui::Entity<EditorState>,
        previous: usize,
        text: &Rope,
        batch: bool,
        cx: &mut VisualTestContext,
    ) {
        let edit = BaseInputEdit {
            start_byte: 0,
            old_end_byte: previous,
            new_end_byte: text.len(),
            start_position: gpui_base::input::Point { row: 0, column: 0 },
            old_end_position: gpui_base::input::Point { row: 0, column: 0 },
            new_end_position: gpui_base::input::Point { row: 0, column: 0 },
        };
        state.update_in(cx, |_, window, cx| {
            if batch {
                highlighter.update_batch(&[(edit, text.clone())], true, window, cx);
            } else {
                highlighter.update(Some(edit), text, true, window, cx);
            }
        });
        cx.executor().advance_clock(PARSE_DEBOUNCE * 2);
        cx.run_until_parked();
    }

    fn parsed_bytes(highlighter: &TreeSitterInputHighlighter) -> Option<usize> {
        let inner = highlighter.inner.borrow();
        let root = inner.tree()?.root_node();
        assert!(!root.has_error(), "tree does not match the text");
        Some(root.end_byte())
    }

    #[gpui::test]
    fn no_tree_over_the_cap_and_a_fresh_one_below_it(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let window = cx.add_window(|window, cx| {
            let state = cx.new(|cx| EditorState::new(window, cx));
            Holder(state)
        });
        let state = window.update(cx, |holder, _, _| holder.0.clone()).unwrap();
        let cx = &mut VisualTestContext::from_window(*window, cx);

        for batch in [false, true] {
            let mut highlighter = TreeSitterInputHighlighter::new("json");
            let small = json(1024);
            let medium = json(512 * 1024);
            let huge = json(MAX_HIGHLIGHT_BYTES + 1024);

            // Opened over the cap: never parsed.
            feed(&mut highlighter, &state, 0, &huge, batch, cx);
            assert_eq!(parsed_bytes(&highlighter), None);

            // Below the cap again (too big for a synchronous parse).
            feed(&mut highlighter, &state, huge.len(), &medium, batch, cx);
            assert_eq!(parsed_bytes(&highlighter), Some(medium.len()));

            // Grown past the cap: the tree is dropped.
            feed(&mut highlighter, &state, medium.len(), &huge, batch, cx);
            assert_eq!(parsed_bytes(&highlighter), None);

            // And a small text is parsed synchronously again.
            feed(&mut highlighter, &state, huge.len(), &small, batch, cx);
            assert_eq!(parsed_bytes(&highlighter), Some(small.len()));
        }
    }

    struct Holder(gpui::Entity<EditorState>);

    impl gpui::Render for Holder {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            gpui::div()
        }
    }
}
