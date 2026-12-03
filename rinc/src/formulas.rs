//! The diagnostics of a document's formulas, at their place in the
//! document: what parsing each formula reported, moved from the formula's
//! own offsets to the source's.

use crate::Diagnostic;
use crate::ast::{Block, BlockKind, InlineKind, Span, each_block, each_inline};
use crate::math;

pub(crate) fn diagnostics(src: &str, blocks: &[Block]) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    each_block(blocks, &mut |b| {
        if let BlockKind::MathBlock { formula, lines, .. } = &b.kind {
            out.extend(placed(formula, lines));
        }
    });
    each_inline(blocks, &mut |i| match &i.kind {
        InlineKind::Math { formula, content, .. } => out.extend(placed(formula, std::slice::from_ref(content))),
        // A `$` left in text opened no formula: `\$` is an escape, not text.
        InlineKind::Text(t) if t.contains('$') => out.extend(lone_dollars(src, i.span.clone())),
        _ => {}
    });
    out
}

/// The `$`s in the text at `span`, each opening a formula that doesn't
/// close on its line, or `$$` that only opens display math on a line of
/// its own.
fn lone_dollars(src: &str, span: Span) -> Vec<Diagnostic> {
    let text = &src[span.clone()];
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(found) = text[at..].find('$') {
        let start = at + found;
        let run = text[start..].bytes().take_while(|&b| b == b'$').count();
        let place = span.start + start..span.start + start + run;
        out.push(match run {
            1 => Diagnostic::error(place, "this `$` opens a formula that isn't closed on its line")
                .help("close it with `$`, or write `\\$` for a dollar sign"),
            _ => Diagnostic::error(place, "display math is `$$` on a line of its own")
                .help("write `\\$` for each dollar sign"),
        });
        at = start + run;
    }
    out
}

/// The diagnostics of `formula`, whose lines (joined with `\n`) stand at
/// `lines` in the source.
fn placed(formula: &math::Parsed, lines: &[Span]) -> Vec<Diagnostic> {
    let mut out = formula.diagnostics.clone();
    for d in &mut out {
        d.span = math::in_source(lines, d.span.start)..math::in_source(lines, d.span.end);
    }
    out
}

#[cfg(test)]
mod tests {
    use crate::Severity;

    fn diags(src: &str) -> Vec<(Severity, &str)> {
        crate::analyze(src).diagnostics().iter().cloned().map(|d| (d.severity, &src[d.span])).collect()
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
        // (The footnote nothing refers to is a warning.)
        let src = "- item $(x$\n\n| h |\n|---|\n| $(y$ |\n\n[^n]: note $(z$";
        let errors = diags(src).into_iter().filter(|d| d.0 == Severity::Error).count();
        assert_eq!(errors, 3, "{:?}", diags(src));
    }

    #[test]
    fn a_lone_dollar_is_an_error() {
        let src = "Costs $5 today.\n\nAnd \\$6, `$x` in code, and $$ here.\n\n$a$ fine.";
        let d = crate::analyze(src).diagnostics().to_vec();
        let found: Vec<(&str, &str)> = d.iter().map(|d| (&src[d.span.clone()], d.message.as_str())).collect();
        assert_eq!(
            found,
            [
                ("$", "this `$` opens a formula that isn't closed on its line"),
                ("$$", "display math is `$$` on a line of its own"),
            ]
        );
    }

    #[test]
    fn each_formula_carries_its_parse() {
        use crate::ast::{BlockKind, InlineKind, each_block, each_inline};
        use crate::math::{self, Mode};
        let a = crate::analyze("a $x^2$ b\n\n$$\n(a\n+ b\n$$");
        let doc = a.document();
        let mut found = Vec::new();
        each_inline(&doc.blocks, &mut |i| {
            if let InlineKind::Math { math, formula, .. } = &i.kind {
                found.push((**formula == math::parse(math, Mode::Inline), math.clone()));
            }
        });
        each_block(&doc.blocks, &mut |b| {
            if let BlockKind::MathBlock { math, formula, .. } = &b.kind {
                found.push((*formula == math::parse(math, Mode::Display), math.clone()));
            }
        });
        assert_eq!(found, [(true, "x^2".to_owned()), (true, "(a\n+ b".to_owned())]);
    }

    #[test]
    fn diagnostics_are_in_source_order() {
        let d = crate::analyze("$$\n(a\n$$\n\nx $(b$").diagnostics().to_vec();
        assert!(d.windows(2).all(|w| w[0].span.start <= w[1].span.start), "{d:?}");
    }
}
