//! Where a document's labels are written. The tree keeps each label's
//! name on what it labels; this finds the `{#name}` (or an image's `#name`)
//! in that node's source.

use crate::ast::{Block, BlockKind, Inline, InlineKind, Label, Span, each_block, each_inline};

pub(crate) fn labels(src: &str, blocks: &[Block]) -> Vec<Label> {
    let mut out = Vec::new();
    let mut add = |name: &Option<String>, span: &Span, written: &dyn Fn(&str) -> String, last: bool| {
        let Some(name) = name else { return };
        let text = &src[span.clone()];
        let needle = written(name);
        let at = if last { text.rfind(&needle) } else { text.find(&needle) };
        if let Some(at) = at {
            let start = span.start + at;
            out.push(Label { name: name.clone(), span: start..start + needle.len() });
        }
    };
    let braced = |n: &str| format!("{{#{n}}}");
    each_block(blocks, &mut |b| match &b.kind {
        // On the heading's line, the closing `$$` line, or the caption.
        BlockKind::Heading { label, .. } | BlockKind::MathBlock { label, .. } => add(label, &b.span, &braced, true),
        BlockKind::Table(t) => add(&t.label, &b.span, &braced, true),
        // On the opening line, before any the container holds.
        BlockKind::Container { label, .. } => add(label, &b.span, &braced, false),
        _ => {}
    });
    // Images' own labels, in figures and elsewhere.
    each_inline(blocks, &mut |i: &Inline| {
        if let InlineKind::Image { id, .. } = &i.kind {
            add(id, &i.span, &|n| format!("#{n}"), true);
        }
    });
    out.sort_by_key(|l| l.span.start);
    out
}

#[cfg(test)]
mod tests {
    fn labels(src: &str) -> Vec<(String, &str)> {
        crate::parse(src).labels.into_iter().map(|l| (l.name, &src[l.span])).collect()
    }

    #[test]
    fn every_kind_of_label_is_found_where_written() {
        let src = "# A {#sec-a}\n\n::: theorem T {#thm}\n$$\nx\n$$ {#eq}\n:::\n\n| h |\n|---|\n| 1 |\n: Cap {#tbl}\n\n\
                   ![Alt](x.png){width=50% #fig}\n\nText ![i](y.png){#inline} here.";
        let found = labels(src);
        let names: Vec<&str> = found.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["sec-a", "thm", "eq", "tbl", "fig", "inline"]);
        assert_eq!(found[0].1, "{#sec-a}");
        assert_eq!(found[4].1, "#fig");
    }

    #[test]
    fn a_label_in_a_title_is_not_the_label() {
        // The heading's own label is the last; text before it stays text.
        let src = "# Use {#x} like this {#real}";
        assert_eq!(labels(src), [("real".to_owned(), "{#real}")]);
    }
}
