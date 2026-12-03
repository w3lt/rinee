//! Citations, the sources they name, and where those are listed.

use rinc::Diagnostic;

use rinc::ast::{BlockKind, Document, InlineKind, ValueKind, each_block, each_inline};

/// What a citation may add to a source: where in it, as a string.
const LOCATORS: &[&str] = &["page", "chapter", "section"];

pub(super) fn check(doc: &Document, out: &mut Vec<Diagnostic>) {
    let mut sources = Vec::new();
    let mut lists = Vec::new();
    each_block(&doc.blocks, &mut |b| match &b.kind {
        BlockKind::Source(s) => sources.push(s),
        BlockKind::References => lists.push(b.span.clone()),
        _ => {}
    });
    for list in lists.iter().skip(1) {
        let d = Diagnostic::error(list.clone(), "the sources are listed already");
        out.push(d.help("keep one `@references()`"));
    }
    let mut first_cite = None;
    let mut cited: Vec<&str> = Vec::new();
    each_inline(&doc.blocks, &mut |i| {
        let InlineKind::Cite(items) = &i.kind else { return };
        first_cite.get_or_insert(i.span.clone());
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
    if let Some(cite) = first_cite.filter(|_| lists.is_empty()) {
        let d = Diagnostic::warning(cite, "the cited sources are listed nowhere");
        out.push(d.help("write `@references()` on a line of its own, where the list goes"));
    }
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
        let analysis = rinc::analyze(src);
        super::super::check(&analysis)
            .into_iter()
            .map(|d| (d.is_error(), src[d.span.clone()].to_owned(), d.message))
            .collect()
    }

    #[test]
    fn a_citation_names_a_declared_source() {
        let src = "@source(a, type=book, title=\"A\")\n@source(b, type=book, title=\"B\")\n\n\
                   As @cite(a, page=\"12\"; c, chapter=\"3\", line=\"4\", section=5) shows.\n\n@references()";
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
        let src = "@source(a, type=book, title=\"A\")\n\n- Item @cite(a).\n\n@references()";
        assert_eq!(found(src), []);
    }

    #[test]
    fn the_sources_are_listed_once() {
        let src = "@source(a, type=book, title=\"A\")\n\nAs @cite(a) shows.";
        assert_eq!(found(src), [(false, "@cite(a)".into(), "the cited sources are listed nowhere".into())]);
        let src = "@source(a, type=book, title=\"A\")\n\nAs @cite(a) shows.\n\n@references()\n\n@references()";
        assert_eq!(found(src), [(true, "@references()".into(), "the sources are listed already".into())]);
    }
}
