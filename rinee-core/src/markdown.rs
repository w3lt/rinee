//! Standard Markdown for other tools: the source as written, with rinee's
//! own syntax rewritten as what GitHub-flavored Markdown reads.

use crate::ast::{Document, Inline, InlineKind};

/// The document as Markdown other tools read.
pub fn export(src: &str, doc: &Document) -> String {
    let mut edits: Vec<(crate::ast::Span, String)> = Vec::new();
    crate::edit::each_inlines(&doc.blocks, &mut |inl| {
        for i in inl {
            let out = inline(src, i);
            if out != src[i.span.clone()] {
                edits.push((i.span.clone(), out));
            }
        }
    });
    edits.sort_by_key(|(span, _)| span.start);
    let mut out = String::with_capacity(src.len());
    let mut at = 0;
    for (span, text) in edits {
        if span.start < at {
            continue;
        }
        out.push_str(&src[at..span.start]);
        out.push_str(&text);
        at = span.end;
    }
    out.push_str(&src[at..]);
    out
}

/// An inline's source, its own syntax rewritten.
fn inline(src: &str, i: &Inline) -> String {
    let tag = |name: &str, attrs: &str, c: &[Inline]| format!("<{name}{attrs}>{}</{name}>", children(src, c));
    match &i.kind {
        InlineKind::Highlight(c) => tag("mark", "", c),
        InlineKind::Sub(c) => tag("sub", "", c),
        InlineKind::Sup(c) => tag("sup", "", c),
        InlineKind::Color { color, background, children: c } => {
            let prop = if *background { "background-color" } else { "color" };
            tag("span", &format!(" style=\"{prop}:{}\"", color.to_hex()), c)
        }
        _ => {
            // The inline as written, its children rewritten in place.
            let mut out = String::new();
            let mut at = i.span.start;
            for c in i.children() {
                out.push_str(&src[at..c.span.start]);
                out.push_str(&inline(src, c));
                at = c.span.end;
            }
            out.push_str(&src[at..i.span.end]);
            out
        }
    }
}

/// Inlines in a row, rewritten, with what lies between them as written.
fn children(src: &str, c: &[Inline]) -> String {
    let (Some(first), Some(last)) = (c.first(), c.last()) else { return String::new() };
    let mut out = String::new();
    let mut at = first.span.start;
    for i in c {
        out.push_str(&src[at..i.span.start]);
        out.push_str(&inline(src, i));
        at = i.span.end;
    }
    out.push_str(&src[at..last.span.end]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn md(src: &str) -> String {
        export(src, &crate::parse(src))
    }

    #[test]
    fn standard_markdown_passes_through() {
        let src = "# Title\n\nSome **bold** and *it*, `code`, [a link](x.md).\n\n- one\n- two\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";
        assert_eq!(md(src), src);
    }

    #[test]
    fn rinee_inline_syntax_becomes_html() {
        assert_eq!(md("A ==key== point."), "A <mark>key</mark> point.");
        assert_eq!(md("H~2~O and m^2^"), "H<sub>2</sub>O and m<sup>2</sup>");
        assert_eq!(
            md("{red}stop{/} {bg:yellow}here{/}"),
            "<span style=\"color:#ff0000\">stop</span> <span style=\"background-color:#ffff00\">here</span>"
        );
        // Nested, and inside standard syntax.
        assert_eq!(md("**a ==b ^c^==**"), "**a <mark>b <sup>c</sup></mark>**");
        assert_eq!(md("| ==x== |\n|---|\n"), "| <mark>x</mark> |\n|---|\n");
    }
}
