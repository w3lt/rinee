//! The Source Manager's model: the document's declared sources, listed and
//! searched, and the edits that add or remove one. The document stays what
//! holds them: each is its `@source(…)` declaration, at the document's
//! start.

use std::ops::Range;

use rinc::Diagnostic;

use crate::buffer::{Buffer, EditKind, Selection};
use rinc::ast::{BlockKind, Document, InlineKind, each_inline, plain_text};

/// What a new source starts as.
pub const TEMPLATE: &str = "@source(id, type=book, title=\"\")";

/// A declared source, as the Source Manager lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    pub id: String,
    /// Where its declaration is.
    pub span: Range<usize>,
    /// Its declaration, as written.
    pub declaration: String,
    /// Its entry, as the citation style writes it.
    pub entry: String,
    /// Whether the document cites it.
    pub cited: bool,
    /// What is wrong in its declaration.
    pub errors: Vec<String>,
}

impl Listed {
    /// Whether `query` is in its id or its entry, case aside.
    pub fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        self.id.to_lowercase().contains(&query) || self.entry.to_lowercase().contains(&query)
    }
}

/// The document's sources, in the order declared, with the errors of
/// `diagnostics` in each.
pub fn listed(src: &str, doc: &Document, diagnostics: &[Diagnostic]) -> Vec<Listed> {
    let mut cited: Vec<&str> = Vec::new();
    each_inline(&doc.blocks, &mut |i| {
        if let InlineKind::Cite(items) = &i.kind {
            cited.extend(items.iter().map(|c| c.source.as_str()));
        }
    });
    let mut out = Vec::new();
    rinc::ast::each_block(&doc.blocks, &mut |b| {
        let BlockKind::Source(s) = &b.kind else { return };
        out.push(Listed {
            id: s.id.clone(),
            span: b.span.clone(),
            declaration: src[b.span.clone()].to_owned(),
            entry: plain_text(&crate::cite::entry(doc, s)),
            cited: cited.contains(&s.id.as_str()),
            errors: diagnostics
                .iter()
                .filter(|d| d.is_error() && b.span.start <= d.span.start && d.span.end <= b.span.end)
                .map(|d| d.message.clone())
                .collect(),
        });
    });
    out
}

/// Where `declaration` goes, and the text that puts it there: on a line
/// after the sources at the document's start, or, if there are none yet,
/// first after the front matter, a blank line before what follows.
pub fn insertion(src: &str, doc: &Document, declaration: &str) -> (Range<usize>, String) {
    let last = doc.blocks.iter().take_while(|b| matches!(b.kind, BlockKind::Source(_))).last();
    if let Some(last) = last {
        return (last.span.end..last.span.end, format!("\n{declaration}"));
    }
    match &doc.front_matter {
        Some(fm) => {
            let rest = src[fm.span.end..].strip_prefix('\n').unwrap_or_default();
            let after = if rest.is_empty() || rest.starts_with('\n') { "" } else { "\n" };
            (fm.span.end..fm.span.end, format!("\n{declaration}{after}"))
        }
        None if src.trim().is_empty() => (0..src.len(), format!("{declaration}\n")),
        None => (0..0, format!("{declaration}\n\n")),
    }
}

/// What removing the source declared at `span` removes: its lines.
pub fn removal(src: &str, span: Range<usize>) -> Range<usize> {
    let end = if src[span.end..].starts_with('\n') { span.end + 1 } else { span.end };
    span.start..end
}

/// Makes `edit` as one undoable change, the selection kept where it was
/// in the text around it (at the edit's start, if it was inside).
pub fn apply(buf: &mut Buffer, (range, text): (Range<usize>, String)) {
    let map = |pos: usize| match pos {
        p if p <= range.start => p,
        p if p >= range.end => p - range.len() + text.len(),
        _ => range.start,
    };
    let sel = buf.selection();
    let after = Selection::new(map(sel.anchor), map(sel.head));
    buf.replace_with_selection(range.clone(), &text, after, EditKind::Other);
    buf.break_undo_group();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `src` with `edit` made.
    fn edited(src: &str, (range, text): (Range<usize>, String)) -> String {
        let mut out = src.to_owned();
        out.replace_range(range, &text);
        out
    }

    #[test]
    fn sources_are_listed_with_their_entry() {
        let src = "@source(b, type=book, title=\"Beta\",\n  year=2001)\n@source(a, type=misc, title=\"Alpha\")\n\nSee @cite(a).";
        let analysis = rinc::analyze(src);
        let doc = analysis.document();
        let listed = listed(src, doc, &crate::diagnostics::check(&analysis));
        let shown: Vec<(&str, &str, bool)> =
            listed.iter().map(|l| (l.id.as_str(), l.entry.as_str(), l.cited)).collect();
        assert_eq!(shown, [("b", "Beta, 2001.", false), ("a", "“Alpha.”", true)]);
        assert_eq!(listed[0].declaration, "@source(b, type=book, title=\"Beta\",\n  year=2001)");
        assert!(listed[0].matches("BET") && listed[0].matches("2001") && !listed[0].matches("alpha"));
        assert!(listed.iter().all(|l| l.errors.is_empty()));
    }

    #[test]
    fn a_source_has_its_errors() {
        let src = "@source(a, type=novel)\n\n@cite(a)";
        let analysis = rinc::analyze(src);
        let doc = analysis.document();
        let listed = listed(src, doc, &crate::diagnostics::check(&analysis));
        assert_eq!(listed[0].errors, ["the source `a` has no `title`", "`novel` isn't a type of work"]);
    }

    #[test]
    fn an_edit_keeps_the_selection_where_it_was() {
        let mut buf = Buffer::new("@source(a, type=book, title=\"A\")\n\nText here.");
        buf.set_selection(Selection::new(37, 41));
        apply(&mut buf, (8..9, "alpha".to_owned()));
        assert_eq!(buf.text(), "@source(alpha, type=book, title=\"A\")\n\nText here.");
        assert_eq!(buf.selection(), Selection::new(41, 45));
        apply(&mut buf, (0..10, String::new()));
        assert_eq!(buf.selection(), Selection::new(31, 35));
        buf.set_selection(Selection::caret(3));
        apply(&mut buf, (0..5, "x".to_owned()));
        assert_eq!(buf.selection(), Selection::caret(0));
        buf.undo();
        assert_eq!(buf.text(), "pha, type=book, title=\"A\")\n\nText here.");
    }

    #[test]
    fn a_new_source_goes_after_the_others() {
        let new = "@source(c, type=book, title=\"C\")";
        let after = |src: &str| edited(src, insertion(src, rinc::analyze(src).document(), new));
        assert_eq!(
            after("---\ntitle: T\n---\n@source(a, type=book, title=\"A\")\n\nText."),
            format!("---\ntitle: T\n---\n@source(a, type=book, title=\"A\")\n{new}\n\nText.")
        );
        assert_eq!(after("---\ntitle: T\n---\nText."), format!("---\ntitle: T\n---\n{new}\n\nText."));
        assert_eq!(after("---\ntitle: T\n---\n\nText."), format!("---\ntitle: T\n---\n{new}\n\nText."));
        assert_eq!(after("# Head\n"), format!("{new}\n\n# Head\n"));
        assert_eq!(after(""), format!("{new}\n"));
        for src in
            ["---\ntitle: T\n---\n@source(a, type=book, title=\"A\")\n\nText.", "---\ntitle: T\n---\nText.", "# H"]
        {
            // Valid Rin; only uncited, which is a warning.
            let analysis = rinc::analyze(after(src));
            assert!(!analysis.diagnostics().iter().any(|d| d.is_error()), "{src}: {:?}", analysis.diagnostics());
        }
    }

    #[test]
    fn removing_a_source_takes_its_lines() {
        let src = "@source(a, type=book,\n  title=\"A\")\n@source(b, type=book, title=\"B\")\n\nText.";
        let analysis = rinc::analyze(src);
        let doc = analysis.document();
        let listed = listed(src, doc, &[]);
        let gone = removal(src, listed[0].span.clone());
        assert_eq!(edited(src, (gone, String::new())), "@source(b, type=book, title=\"B\")\n\nText.");
    }
}
