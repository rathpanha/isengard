//! Apply LSP [`TextEdit`] / [`WorkspaceEdit`] to strings and open buffers.

use std::collections::HashMap;
use std::path::PathBuf;

use anyhow::{Context as _, bail};
use gpui_kit::component::input::{Rope, RopeExt as _};
use lsp_types::{
    DocumentChanges, OneOf, OptionalVersionedTextDocumentIdentifier, Position, Range,
    TextDocumentEdit, TextEdit, Uri, WorkspaceEdit,
};

use super::uri::uri_to_path;

/// Apply `edits` to `text` (LSP UTF-16 positions). Edits are applied bottom-up.
pub fn apply_text_edits(text: &str, edits: &[TextEdit]) -> String {
    if edits.is_empty() {
        return text.to_owned();
    }
    let mut ordered: Vec<&TextEdit> = edits.iter().collect();
    ordered.sort_by(|a, b| {
        b.range
            .start
            .cmp(&a.range.start)
            .then(b.range.end.cmp(&a.range.end))
    });
    let mut rope = Rope::from(text);
    for edit in ordered {
        let start = rope.position_to_offset(&edit.range.start);
        let end = rope.position_to_offset(&edit.range.end);
        let start = start.min(rope.len());
        let end = end.min(rope.len()).max(start);
        rope.replace(start..end, &edit.new_text);
    }
    rope.to_string()
}

/// `edits` in the order to hand to Kit's `apply_lsp_edits`. It applies them one
/// after another, each resolved against the text the previous one left, while
/// every LSP edit refers to the *original* text: top-down, each edit moves the
/// later ones and the text comes out cut and shifted. Last position first keeps
/// the earlier ones valid; edits at the same position keep their order.
pub fn bottom_up(edits: &[TextEdit]) -> Vec<TextEdit> {
    let mut indexed: Vec<(usize, &TextEdit)> = edits.iter().enumerate().collect();
    indexed.sort_by(|(ia, a), (ib, b)| {
        b.range
            .start
            .cmp(&a.range.start)
            .then(b.range.end.cmp(&a.range.end))
            .then(ib.cmp(ia))
    });
    indexed.into_iter().map(|(_, e)| e.clone()).collect()
}

/// Servers format inserted code their own way (jdtls: Eclipse's default,
/// tabs). Turn the tabs that start a line of inserted text into `tab_size`
/// spaces, for files indented with spaces.
pub fn tabs_to_spaces(edits: &[TextEdit], tab_size: usize) -> Vec<TextEdit> {
    edits
        .iter()
        .map(|edit| {
            let mut out = String::with_capacity(edit.new_text.len());
            for (i, line) in edit.new_text.split_inclusive('\n').enumerate() {
                // The first line continues text that is already in the file.
                let at_line_start = i > 0 || edit.range.start.character == 0;
                if at_line_start {
                    let tabs = line.chars().take_while(|c| *c == '\t').count();
                    out.push_str(&" ".repeat(tabs * tab_size));
                    out.push_str(&line[tabs..]);
                } else {
                    out.push_str(line);
                }
            }
            TextEdit {
                range: edit.range,
                new_text: out,
            }
        })
        .collect()
}

/// One edit turning `old` into `new`, trimmed to the differing lines so the
/// cursor and scroll outside them stay put. `None` when they are equal.
pub fn replace_edit(old: &str, new: &str) -> Option<TextEdit> {
    if old == new {
        return None;
    }
    let o: Vec<&str> = old.split_inclusive('\n').collect();
    let n: Vec<&str> = new.split_inclusive('\n').collect();
    let pre = o.iter().zip(&n).take_while(|(a, b)| a == b).count();
    let suf = o[pre..]
        .iter()
        .rev()
        .zip(n[pre..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let end_line = o.len() - suf;
    let end = if end_line < o.len() || old.ends_with('\n') || o.is_empty() {
        Position::new(end_line as u32, 0)
    } else {
        // Replacing through an unterminated last line: end at its last character.
        let last = o[o.len() - 1];
        Position::new(o.len() as u32 - 1, last.encode_utf16().count() as u32)
    };
    Some(TextEdit {
        range: Range::new(Position::new(pre as u32, 0), end),
        new_text: n[pre..n.len() - suf].concat(),
    })
}

/// Paths + text edits from a [`WorkspaceEdit`] (documentChanges preferred).
pub fn workspace_edit_file_edits(
    edit: &WorkspaceEdit,
) -> anyhow::Result<Vec<(PathBuf, Vec<TextEdit>)>> {
    let mut by_path: HashMap<PathBuf, Vec<TextEdit>> = HashMap::new();

    if let Some(DocumentChanges::Edits(doc_edits)) = edit.document_changes.as_ref() {
        for doc in doc_edits {
            push_document_edit(&mut by_path, doc)?;
        }
    } else if let Some(DocumentChanges::Operations(ops)) = edit.document_changes.as_ref() {
        for op in ops {
            match op {
                lsp_types::DocumentChangeOperation::Edit(doc) => {
                    push_document_edit(&mut by_path, doc)?;
                }
                lsp_types::DocumentChangeOperation::Op(_) => {
                    bail!("workspace resource operations are not supported");
                }
            }
        }
    } else if let Some(changes) = edit.changes.as_ref() {
        for (uri, edits) in changes {
            let path = path_from_uri(uri)?;
            by_path.entry(path).or_default().extend(edits.clone());
        }
    }

    Ok(by_path.into_iter().collect())
}

fn push_document_edit(
    by_path: &mut HashMap<PathBuf, Vec<TextEdit>>,
    doc: &TextDocumentEdit,
) -> anyhow::Result<()> {
    let path = path_from_versioned(&doc.text_document)?;
    let edits: Vec<TextEdit> = doc
        .edits
        .iter()
        .map(|e| match e {
            OneOf::Left(edit) => edit.clone(),
            OneOf::Right(annotated) => annotated.text_edit.clone(),
        })
        .collect();
    by_path.entry(path).or_default().extend(edits);
    Ok(())
}

fn path_from_versioned(doc: &OptionalVersionedTextDocumentIdentifier) -> anyhow::Result<PathBuf> {
    path_from_uri(&doc.uri)
}

fn path_from_uri(uri: &Uri) -> anyhow::Result<PathBuf> {
    uri_to_path(uri).with_context(|| format!("edit URI is not a file path: {}", uri.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replace_edit_round_trips_and_stays_minimal() {
        for (old, new) in [
            ("a\n  b\nc\n", "a\nb\nc\n"),
            ("a\nb", "a\nb\n"),
            ("a\nb\n", "a\nb"),
            ("x\n", "y\n"),
            ("same\n", "same\n"),
            ("", "new\n"),
            ("é\n  é", "é\né\n"),
        ] {
            match replace_edit(old, new) {
                Some(e) => assert_eq!(apply_text_edits(old, &[e]), new, "{old:?} -> {new:?}"),
                None => assert_eq!(old, new),
            }
        }
        let e = replace_edit("a\n  b\nc\n", "a\nb\nc\n").unwrap();
        assert_eq!(
            (e.range.start.line, e.range.end.line),
            (1, 2),
            "only line 2 touched"
        );
    }

    fn edit(sl: u32, sc: u32, el: u32, ec: u32, new: &str) -> TextEdit {
        TextEdit {
            range: Range {
                start: Position {
                    line: sl,
                    character: sc,
                },
                end: Position {
                    line: el,
                    character: ec,
                },
            },
            new_text: new.into(),
        }
    }

    /// jdtls answers a rename with ONE edit from the first to the last
    /// occurrence (a minimal diff) whose text repeats everything in between.
    #[test]
    fn a_single_edit_spanning_many_lines_is_applied() {
        let text = "class A {\n  private final M mapper;\n\n  void f() {\n    mapper.run();\n    mapper.stop();\n  }\n}\n";
        let spanning = TextEdit {
            range: Range::new(Position::new(1, 18), Position::new(5, 10)),
            new_text: "renamed;\n\n  void f() {\n    renamed.run();\n    renamed".into(),
        };
        let out = apply_text_edits(text, &[spanning]);
        assert_eq!(
            out,
            "class A {\n  private final M renamed;\n\n  void f() {\n    renamed.run();\n    renamed.stop();\n  }\n}\n"
        );
    }

    #[test]
    fn applies_edits_bottom_up() {
        let text = "hello\nworld\n";
        let out = apply_text_edits(
            text,
            &[edit(0, 0, 0, 5, "HELLO"), edit(1, 0, 1, 5, "WORLD")],
        );
        assert_eq!(out, "HELLO\nWORLD\n");
    }

    #[test]
    fn bottom_up_keeps_every_edit_on_the_original_text() {
        // What jdtls sends for a format: several edits, top to bottom.
        let text = "class A {\n\tint a;\n\tint b;\n}\n";
        let edits = [
            edit(1, 0, 1, 1, "  "),
            edit(2, 0, 2, 1, "  "),
            edit(1, 6, 1, 6, " // x"),
        ];
        let want = apply_text_edits(text, &edits);
        // Kit applies them one by one in the order given.
        let mut rope = text.to_owned();
        for e in bottom_up(&edits) {
            rope = apply_text_edits(&rope, &[e]);
        }
        assert_eq!(rope, want);
        assert_eq!(want, "class A {\n  int a // x;\n  int b;\n}\n");
        // Top-down is what corrupted the buffer.
        let mut wrong = text.to_owned();
        for e in &edits {
            wrong = apply_text_edits(&wrong, std::slice::from_ref(e));
        }
        assert_ne!(wrong, want);
    }

    #[test]
    fn same_position_inserts_keep_their_order() {
        let edits = [edit(0, 0, 0, 0, "a"), edit(0, 0, 0, 0, "b")];
        let mut text = String::new();
        for e in bottom_up(&edits) {
            text = apply_text_edits(&text, &[e]);
        }
        assert_eq!(text, "ab");
    }

    #[test]
    fn inserted_tabs_become_spaces_only_at_line_starts() {
        let e = edit(2, 64, 2, 64, "\n\n\tpublic A() {\n\t\tsuper();\n\t}");
        assert_eq!(
            tabs_to_spaces(&[e], 2)[0].new_text,
            "\n\n  public A() {\n    super();\n  }"
        );
        // Mid-line insert: its first line is not a line start.
        let mid = edit(0, 5, 0, 5, "\tx\n\ty");
        assert_eq!(tabs_to_spaces(&[mid], 4)[0].new_text, "\tx\n    y");
    }

    #[test]
    fn insert_at_start() {
        let out = apply_text_edits("abc", &[edit(0, 0, 0, 0, "xy")]);
        assert_eq!(out, "xyabc");
    }
}
