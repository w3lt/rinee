//! Blocks the Insert menu adds, with where the caret goes in each.

use std::ops::Range;

/// The text a template inserts and what to select in it after: `‸` marks
/// the caret, two of them a placeholder to type over.
const TEMPLATES: &[(&str, &str)] = &[
    ("table", "| ‸Column‸ | Column |\n| ------ | ------ |\n| Cell   | Cell   |"),
    ("math", "$$\n‸\n$$"),
    ("code", "```‸\n\n```"),
    ("diagram", "```mermaid\nflowchart LR\n    A[‸Start‸] --> B[Finish]\n```"),
    ("note", "::: note\n‸\n:::"),
    ("tip", "::: tip\n‸\n:::"),
    ("warning", "::: warning\n‸\n:::"),
    ("important", "::: important\n‸\n:::"),
    ("caution", "::: caution\n‸\n:::"),
    ("theorem", "::: theorem\n‸\n:::"),
    ("lemma", "::: lemma\n‸\n:::"),
    ("definition", "::: definition\n‸\n:::"),
    ("example", "::: example\n‸\n:::"),
    ("proof", "::: proof\n‸\n:::"),
    ("rule", "---‸"),
];

/// The names the Insert menu uses, in its order.
pub fn names() -> impl Iterator<Item = &'static str> {
    TEMPLATES.iter().map(|(n, _)| *n)
}

/// The text of template `name` and the range to select in it.
pub fn template(name: &str) -> Option<(String, Range<usize>)> {
    let (_, t) = TEMPLATES.iter().find(|(n, _)| *n == name)?;
    let marks: Vec<usize> = t.match_indices('‸').map(|(i, _)| i).collect();
    let text = t.replace('‸', "");
    let sel = match marks[..] {
        [a] => a..a,
        // The second mark's offset counts the first one's bytes.
        [a, b] => a..b - '‸'.len_utf8(),
        _ => text.len()..text.len(),
    };
    Some((text, sel))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::{BlockKind, ContainerKind};
    use crate::parse;

    #[test]
    fn each_template_is_the_block_it_names() {
        for name in names() {
            let (text, sel) = template(name).unwrap();
            assert!(sel.end <= text.len() && text.is_char_boundary(sel.start), "{name}");
            let doc = parse(&text);
            assert_eq!(doc.blocks.len(), 1, "{name}: {text:?}");
            let ok = match (&doc.blocks[0].kind, name) {
                (BlockKind::Table(t), "table") => t.header.len() == 2 && t.rows.len() == 1,
                (BlockKind::MathBlock { .. }, "math") | (BlockKind::CodeBlock { .. }, "code") => true,
                (BlockKind::CodeBlock { lang, code, .. }, "diagram") => {
                    crate::diagram::is_diagram(lang) && crate::diagram::svg(code).is_ok()
                }
                (BlockKind::ThematicBreak, "rule") => true,
                (BlockKind::Container { kind, .. }, _) => ContainerKind::from_name(name) == Some(*kind),
                _ => false,
            };
            assert!(ok, "{name} parsed as {:?}", doc.blocks[0].kind);
        }
    }

    #[test]
    fn placeholders_are_selected() {
        let (text, sel) = template("table").unwrap();
        assert_eq!(&text[sel], "Column");
        let (text, sel) = template("note").unwrap();
        assert_eq!((sel.start, sel.end), (9, 9));
        assert_eq!(&text[..sel.start], "::: note\n");
        assert!(template("nope").is_none());
    }
}
