//! Where a document's labels are written. The tree keeps each label's
//! name on what it labels; this finds the `{#name}` (or an image's `#name`)
//! in that node's source.

use crate::Diagnostic;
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

/// Labels written where one goes (ending a heading, a container's line or
/// a caption) that aren't labels, such as `{#a b}`: they would be text.
pub(crate) fn malformed(src: &str, blocks: &[Block]) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let mut line = |span: Span| {
        let text = src[span.clone()].trim_end();
        let Some(open) = text.rfind("{#").filter(|_| text.ends_with('}')) else { return };
        let at = span.start + open..span.start + text.len();
        out.push(
            Diagnostic::error(at, format!("`{}` isn't a label", &text[open..]))
                .help("a label is `{#name}`, the name letters, digits, `-`, `_`, `:` and `.`"),
        );
    };
    let first_line = |b: &Block| b.span.start..src[b.span.clone()].find('\n').map_or(b.span.end, |e| b.span.start + e);
    let last_line =
        |b: &Block| src[b.span.clone()].rfind('\n').map_or(b.span.start, |e| b.span.start + e + 1)..b.span.end;
    each_block(blocks, &mut |b| match &b.kind {
        BlockKind::Heading { label: None, .. } | BlockKind::Container { label: None, .. } => line(first_line(b)),
        BlockKind::Table(t) if t.caption.is_some() && t.label.is_none() => line(last_line(b)),
        _ => {}
    });
    out
}

#[cfg(test)]
mod tests {
    fn labels(src: &str) -> Vec<(String, &str)> {
        crate::analyze(src).document().labels.clone().into_iter().map(|l| (l.name, &src[l.span])).collect()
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
    fn a_malformed_label_is_an_error() {
        let src = "# Title {#a b}\n\n::: note N {#}\nx\n:::\n\n| h |\n|---|\n| 1 |\n: Cap {#c!}\n\n# Fine {#ok}";
        let found: Vec<&str> = crate::analyze(src).diagnostics().iter().map(|d| &src[d.span.clone()]).collect();
        assert_eq!(found, ["{#a b}", "{#}", "{#c!}"]);
    }

    #[test]
    fn a_label_in_a_title_is_not_the_label() {
        // The heading's own label is the last; text before it stays text.
        let src = "# Use {#x} like this {#real}";
        assert_eq!(labels(src), [("real".to_owned(), "{#real}")]);
    }
}
