//! What is wrong with a document: the diagnostics of every stage that
//! reads it, together.
//!
//! [`check`] gives what can be known from the document alone: what parsing
//! found, and the checks of its meaning. Stages that need more (the PDF's
//! images and fonts) add theirs where they run. The editor and the PDF
//! export both start from `check`, so they agree on what is wrong.

mod citations;
mod front_matter;
mod images;
mod references;
mod sources;

pub use rinc::{Diagnostic, Severity};

use rinc::Analysis;

/// Everything wrong with the analyzed document that it alone shows, in
/// source order.
pub fn check(analysis: &Analysis) -> Vec<Diagnostic> {
    let doc = analysis.document();
    let mut out = analysis.diagnostics().to_vec();
    front_matter::check(doc, &mut out);
    images::check(doc, &mut out);
    sources::check(doc, &mut out);
    citations::check(doc, &mut out);
    let numbering = crate::refs::numbering(analysis);
    references::check(doc, &numbering, &mut out);
    sort(&mut out);
    out
}

pub use images::drawable as figure_is_drawable;

/// Puts diagnostics in source order.
pub fn sort(diagnostics: &mut [Diagnostic]) {
    diagnostics.sort_by_key(|d| (d.span.start, d.span.end));
}

/// Whether any of `diagnostics` is an error.
pub fn has_errors(diagnostics: &[Diagnostic]) -> bool {
    diagnostics.iter().any(Diagnostic::is_error)
}

/// The 1-based line of `src` that byte `at` is on.
pub fn line_of(src: &str, at: usize) -> usize {
    src.as_bytes()[..at.min(src.len())].iter().filter(|&&b| b == b'\n').count() + 1
}

/// `d` as one line for a person: "Line 3: unknown name `@foo`; write …".
pub fn describe(src: &str, d: &Diagnostic) -> String {
    format!("Line {}: {d}", line_of(src, d.span.start))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_gives_parse_diagnostics_in_order() {
        let src = "$$\n(a\n$$\n\nx $@(b)$";
        let d = check(&rinc::analyze(src));
        assert_eq!(d.len(), 2, "{d:?}");
        assert!(d[0].is_error() && !d[1].is_error());
        assert!(has_errors(&d));
    }

    /// The documents rinee writes for people to start from must be right.
    #[test]
    fn the_guide_starters_and_templates_are_clean() {
        let mut docs = vec![("guide".to_owned(), crate::GUIDE.to_owned())];
        docs.extend(crate::starters::names().map(|n| (n.to_owned(), crate::starters::starter(n).unwrap().to_owned())));
        docs.extend(crate::templates::names().map(|n| (n.to_owned(), crate::templates::template(n).unwrap().0)));
        for (name, src) in docs {
            let d = check(&rinc::analyze(src.as_str()));
            let described: Vec<String> = d.iter().map(|d| describe(&src, d)).collect();
            assert!(d.is_empty(), "{name}: {described:?}");
        }
    }

    #[test]
    fn described_with_their_line() {
        let src = "# T\n\nSee $(x$.";
        let d = check(&rinc::analyze(src));
        assert_eq!(describe(src, &d[0]), format!("Line 3: {}", d[0]));
        assert_eq!(line_of(src, 0), 1);
        assert_eq!(line_of(src, src.len()), 3);
    }
}
