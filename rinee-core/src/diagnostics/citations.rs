//! Citations and the sources they name.

use rinc::Diagnostic;

use crate::ast::{BlockKind, Document, InlineKind, ValueKind, each_block, each_inline};

/// What a citation may add to a source: where in it, as a string.
const LOCATORS: &[&str] = &["page", "chapter", "section"];

pub(super) fn check(doc: &Document, out: &mut Vec<Diagnostic>) {
    let mut sources = Vec::new();
    each_block(&doc.blocks, &mut |b| {
        if let BlockKind::Source(s) = &b.kind {
            sources.push(s);
        }
    });
    let mut cited: Vec<&str> = Vec::new();
    each_inline(&doc.blocks, &mut |i| {
        let InlineKind::Cite(items) = &i.kind else { return };
        for c in items {
            cited.push(&c.source);
            if !sources.iter().any(|s| s.id == c.source) {
                let d = Diagnostic::error(c.source_span.clone(), format!("no source is declared as `{}`", c.source));
                out.push(d.help(format!(
                    "declare it at the document's start: `@source({}, type=book, title=\"…\")`",
                    c.source
                )));
            }
            for a in &c.args {
                let key = a.key.as_deref().unwrap_or_default();
                if !LOCATORS.contains(&key) || !matches!(a.value.kind, ValueKind::Str(_)) {
                    let d = Diagnostic::error(a.span.clone(), format!("a citation can't add `{key}`"));
                    out.push(d.help("it may add `page=\"12\"`, `chapter=\"3\"` or `section=\"2.1\"`"));
                }
            }
        }
    });
    for s in sources {
        if !s.id.is_empty() && !cited.contains(&s.id.as_str()) {
            let d = Diagnostic::warning(s.id_span.clone(), format!("nothing cites the source `{}`", s.id));
            out.push(d.help(format!("cite it with `@cite({})`, or remove it", s.id)));
        }
    }
}

#[cfg(test)]
mod tests {
    fn found(src: &str) -> Vec<(bool, String, String)> {
        let doc = crate::parse(src);
        super::super::check(&doc)
            .into_iter()
            .map(|d| (d.is_error(), src[d.span.clone()].to_owned(), d.message))
            .collect()
    }

    #[test]
    fn a_citation_names_a_declared_source() {
        let src = "@source(a, type=book, title=\"A\")\n@source(b, type=book, title=\"B\")\n\n\
                   As @cite(a, page=\"12\"; c, chapter=\"3\", line=\"4\", section=5) shows.";
        assert_eq!(
            found(src),
            [
                (false, "b".into(), "nothing cites the source `b`".into()),
                (true, "c".into(), "no source is declared as `c`".into()),
                (true, "line=\"4\"".into(), "a citation can't add `line`".into()),
                (true, "section=5".into(), "a citation can't add `section`".into()),
            ]
        );
    }

    #[test]
    fn a_source_is_cited_from_anywhere() {
        let src = "@source(a, type=book, title=\"A\")\n\n- Item @cite(a).\n";
        assert_eq!(found(src), []);
    }
}
