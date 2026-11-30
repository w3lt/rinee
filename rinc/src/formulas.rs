//! The diagnostics of a document's formulas, at their place in the
//! document: each formula is parsed as Rin math and what it reports is
//! moved from the formula's own offsets to the source's.

use crate::Diagnostic;
use crate::ast::{Block, BlockKind, InlineKind, Span, each_block, each_inline};
use crate::math::{self, Mode};

pub(crate) fn diagnostics(blocks: &[Block]) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    each_block(blocks, &mut |b| {
        if let BlockKind::MathBlock { math, lines, .. } = &b.kind {
            out.extend(placed(math, Mode::Display, lines));
        }
    });
    each_inline(blocks, &mut |i| {
        if let InlineKind::Math { math, content } = &i.kind {
            out.extend(placed(math, Mode::Inline, std::slice::from_ref(content)));
        }
    });
    out
}

/// The diagnostics of formula `math`, whose lines (joined with `\n`) stand
/// at `lines` in the source.
fn placed(math: &str, mode: Mode, lines: &[Span]) -> Vec<Diagnostic> {
    let at = |offset: usize| {
        // The line holding `offset`: each line is followed by one `\n`.
        let mut start = 0;
        for line in lines {
            let len = line.end - line.start;
            if offset <= start + len {
                return line.start + (offset - start);
            }
            start += len + 1;
        }
        lines.last().map_or(0, |l| l.end)
    };
    let mut out = math::parse(math, mode).diagnostics;
    for d in &mut out {
        d.span = at(d.span.start)..at(d.span.end);
    }
    out
}

#[cfg(test)]
mod tests {
    use crate::Severity;

    fn diags(src: &str) -> Vec<(Severity, &str)> {
        crate::parse(src).diagnostics.into_iter().map(|d| (d.severity, &src[d.span])).collect()
    }

    #[test]
    fn inline_formulas_report_at_their_place() {
        assert_eq!(diags("a $x + (y$ b"), [(Severity::Error, "(")]);
        assert_eq!(diags("a $@(x)$"), [(Severity::Warning, "@(x)")]);
        assert!(diags("a $x^2$ and $y$").is_empty());
    }

    #[test]
    fn display_formulas_report_across_lines() {
        // Inside a quote, each line's `> ` is not part of the formula.
        let src = "> $$\n> a = b\n> + @nope\n> $$";
        assert_eq!(diags(src), [(Severity::Error, "@nope")]);
    }

    #[test]
    fn formulas_anywhere_are_checked() {
        let src = "- item $(x$\n\n| h |\n|---|\n| $(y$ |\n\n[^n]: note $(z$";
        assert_eq!(diags(src).len(), 3, "{:?}", diags(src));
    }

    #[test]
    fn diagnostics_are_in_source_order() {
        let d = crate::parse("$$\n(a\n$$\n\nx $(b$").diagnostics;
        assert!(d.windows(2).all(|w| w[0].span.start <= w[1].span.start), "{d:?}");
    }
}
