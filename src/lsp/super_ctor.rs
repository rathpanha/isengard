//! "Add public no-args constructor to <Super>": jdtls fixes a missing super
//! constructor only by adding one to the subclass. IntelliJ also offers the
//! other way round, so we compute that edit ourselves from jdtls' diagnostic.

use lsp_types::Position;

/// Superclass named by jdtls' "Implicit super constructor X() is undefined…" /
/// "…for default constructor…" / "Implicit super constructor X() is undefined. Must
/// explicitly invoke another constructor" diagnostics.
pub fn missing_super_ctor(message: &str) -> Option<&str> {
    let rest = message.strip_prefix("Implicit super constructor ")?;
    let name = rest.split_once("() is undefined")?.0;
    (!name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '$'))
    .then_some(name)
}

/// `(line, utf-16 column)` of the identifier after `extends` in `line`.
pub fn extends_target(line: &str, name: &str) -> Option<(u32, u32)> {
    let at = line.find("extends")? + "extends".len();
    let rel = line[at..].find(name)?;
    let byte = at + rel;
    Some((0, line[..byte].encode_utf16().count() as u32))
}

/// Where to put `public <name>() {}` in `text` (right after the class' opening
/// brace) and the text to insert, indented like the file.
pub fn no_args_edit(text: &str, name: &str, unit: &str) -> Option<(Position, String)> {
    let decl = ["class ", "enum ", "record "]
        .iter()
        .filter_map(|kw| {
            let mut from = 0;
            while let Some(i) = text[from..].find(&format!("{kw}{name}")) {
                let at = from + i;
                let end = at + kw.len() + name.len();
                let boundary = text[end..]
                    .chars()
                    .next()
                    .is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '$'));
                let line_start = text[..at].rfind('\n').map_or(0, |n| n + 1);
                let commented =
                    text[line_start..at].contains("//") || text[line_start..at].contains('*');
                if boundary && !commented {
                    return Some(end);
                }
                from = end;
            }
            None
        })
        .min()?;
    let brace = decl + text[decl..].find('{')?;
    let after = brace + 1;
    let line = text[..after].matches('\n').count() as u32;
    let line_start = text[..after].rfind('\n').map_or(0, |n| n + 1);
    let col = text[line_start..after].encode_utf16().count() as u32;
    Some((
        Position::new(line, col),
        format!("\n{unit}public {name}() {{\n{unit}}}\n"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_superclass_from_jdtls_messages() {
        assert_eq!(
            missing_super_ctor(
                "Implicit super constructor GlobalException() is undefined for default constructor. Must define an explicit constructor"
            ),
            Some("GlobalException")
        );
        assert_eq!(
            missing_super_ctor(
                "Implicit super constructor Base() is undefined. Must explicitly invoke another constructor"
            ),
            Some("Base")
        );
        assert_eq!(missing_super_ctor("Syntax error on token"), None);
    }

    #[test]
    fn finds_the_name_after_extends() {
        let line = "public class Sub extends GlobalException {";
        let (_, col) = extends_target(line, "GlobalException").unwrap();
        assert_eq!(&line[col as usize..], "GlobalException {");
    }

    #[test]
    fn inserts_after_the_class_brace_with_the_files_indent() {
        let text = "package a;\n\n// class GlobalException {\npublic class GlobalException extends RuntimeException {\n  private final int x;\n}\n";
        let (pos, new_text) = no_args_edit(text, "GlobalException", "  ").unwrap();
        assert_eq!((pos.line, pos.character), (3, 55));
        assert_eq!(new_text, "\n  public GlobalException() {\n  }\n");
        assert!(no_args_edit(text, "Other", "  ").is_none());
        // `class GlobalExceptionHandler` is not `GlobalException`.
        assert!(no_args_edit("class GlobalExceptionHandler {}", "GlobalException", "  ").is_none());
    }
}
