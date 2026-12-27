//! Blocks the Insert menu adds, with where the caret goes in each.

use std::ops::Range;

/// The text a template inserts and what to select in it after: `‸` marks
/// the caret, two of them a placeholder to type over.
const TEMPLATES: &[(&str, &str)] = &[
    ("table", "@table()\n@header(‸Column‸; Column)\n@row(Cell; Cell)\n@end(table)"),
    ("math", "@math()\n‸\n@end(math)"),
    ("code", "@code(‸)\n\n@end(code)"),
    ("note", "@callout(note)\n‸\n@end(callout)"),
    ("tip", "@callout(tip)\n‸\n@end(callout)"),
    ("warning", "@callout(warning)\n‸\n@end(callout)"),
    ("important", "@callout(important)\n‸\n@end(callout)"),
    ("caution", "@callout(caution)\n‸\n@end(callout)"),
    ("theorem", "@callout(theorem)\n‸\n@end(callout)"),
    ("lemma", "@callout(lemma)\n‸\n@end(callout)"),
    ("definition", "@callout(definition)\n‸\n@end(callout)"),
    ("example", "@callout(example)\n‸\n@end(callout)"),
    ("proof", "@callout(proof)\n‸\n@end(callout)"),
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
    use rinc::ast::{BlockKind, ContainerKind};

    #[test]
    fn each_template_is_the_block_it_names() {
        for name in names() {
            let (text, sel) = template(name).unwrap();
            assert!(sel.end <= text.len() && text.is_char_boundary(sel.start), "{name}");
            let analysis = rinc::analyze(text.as_str());
            let doc = analysis.document();
            assert_eq!(doc.blocks.len(), 1, "{name}: {text:?}");
            let ok = match (&doc.blocks[0].kind, name) {
                (BlockKind::Table(t), "table") => {
                    t.grid().is_some_and(|g| (g.columns, g.headers, g.rows.len()) == (2, 1, 2))
                }
                (BlockKind::MathBlock { .. }, "math") | (BlockKind::CodeBlock { .. }, "code") => true,
                (BlockKind::ThematicBreak, "rule") => true,
                (BlockKind::Container { kind, .. }, _) => ContainerKind::from_name(name) == *kind,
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
        assert_eq!((sel.start, sel.end), (15, 15));
        assert_eq!(&text[..sel.start], "@callout(note)\n");
        assert!(template("nope").is_none());
    }
}
