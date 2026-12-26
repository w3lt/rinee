//! Sources and citations: the fields a source has and what each holds,
//! what a citation may add, and what is wrong with a document's sources
//! and citations.

use crate::Diagnostic;
use crate::ast::{Arg, BlockKind, Document, Inline, InlineKind, Source, Value, ValueKind, each_block, each_inline};

/// What is wrong with the document's sources and citations.
pub(crate) fn check(doc: &Document, out: &mut Vec<Diagnostic>) {
    sources(doc, out);
    citations(doc, out);
}

/// How citations and the list of sources are written: an established
/// standard, named by the front matter's `citation-style`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CitationStyle {
    /// IEEE: sources listed and numbered in the order first cited.
    #[default]
    Ieee,
}

/// The citation styles, as the front matter names them.
pub const CITATION_STYLES: &[(&str, CitationStyle)] = &[("ieee", CitationStyle::Ieee)];

/// The citation style `value` names: `ieee`.
pub fn citation_style(value: &str) -> Option<CitationStyle> {
    CITATION_STYLES.iter().find(|(name, _)| *name == value).map(|&(_, s)| s)
}

/// Where in a source a citation points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocatorKind {
    Page,
    Chapter,
    Section,
}

/// What a citation may add to a source, as a string: where in it.
pub const LOCATORS: &[(&str, LocatorKind)] =
    &[("page", LocatorKind::Page), ("chapter", LocatorKind::Chapter), ("section", LocatorKind::Section)];

/// A place in a source: `page="12"`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Locator {
    pub kind: LocatorKind,
    pub value: String,
}

/// Where in its source a citation points: the first of its arguments
/// that is a locator written as a string.
pub(crate) fn locator(args: &[Arg]) -> Option<Locator> {
    args.iter().find_map(|a| {
        let ValueKind::Str(value) = &a.value.kind else { return None };
        let key = a.key.as_deref()?;
        let &(_, kind) = LOCATORS.iter().find(|(name, _)| *name == key)?;
        Some(Locator { kind, value: value.clone() })
    })
}

/// Citations naming declared sources and adding only locators; sources
/// listed once, and cited.
fn citations(doc: &Document, out: &mut Vec<Diagnostic>) {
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
                if !LOCATORS.iter().any(|(name, _)| *name == key) || !matches!(a.value.kind, ValueKind::Str(_)) {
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

/// What a source's field holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind {
    /// One of [`TYPES`].
    Type,
    /// A string, or `@format(…)` for text with markup.
    Text,
    String,
    Number,
    /// A list of `@person(…)` and `@org(…)`.
    Names,
}

/// A field a source may have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Field {
    pub name: &'static str,
    pub kind: FieldKind,
    /// How it is written: `year=1984`.
    pub example: &'static str,
}

/// Every field a source may have, in the order they are listed.
pub const FIELDS: &[Field] = &[
    Field { name: "type", kind: FieldKind::Type, example: "type=book" },
    Field { name: "title", kind: FieldKind::Text, example: "title=\"…\"" },
    Field { name: "authors", kind: FieldKind::Names, example: "authors=[@person(given=\"Ada\", family=\"Lovelace\")]" },
    Field { name: "editors", kind: FieldKind::Names, example: "editors=[@person(given=\"Ada\", family=\"Lovelace\")]" },
    Field { name: "year", kind: FieldKind::Number, example: "year=1984" },
    Field { name: "container", kind: FieldKind::Text, example: "container=\"Nature\"" },
    Field { name: "publisher", kind: FieldKind::String, example: "publisher=\"…\"" },
    Field { name: "place", kind: FieldKind::String, example: "place=\"…\"" },
    Field { name: "edition", kind: FieldKind::String, example: "edition=\"2\"" },
    Field { name: "volume", kind: FieldKind::String, example: "volume=\"12\"" },
    Field { name: "issue", kind: FieldKind::String, example: "issue=\"3\"" },
    Field { name: "pages", kind: FieldKind::String, example: "pages=\"12–19\"" },
    Field { name: "doi", kind: FieldKind::String, example: "doi=\"10.1000/xyz\"" },
    Field { name: "isbn", kind: FieldKind::String, example: "isbn=\"…\"" },
    Field { name: "url", kind: FieldKind::String, example: "url=\"https://…\"" },
];

/// The kinds of work a source is: the values of its `type`.
pub const TYPES: &[&str] = &["article", "book", "chapter", "paper", "report", "thesis", "webpage", "misc"];

/// The fields every source has.
pub const REQUIRED: &[&str] = &["type", "title"];

/// Each source declared once, with known fields of their kinds and those
/// every source needs.
fn sources(doc: &Document, out: &mut Vec<Diagnostic>) {
    let mut ids: Vec<&str> = Vec::new();
    each_block(&doc.blocks, &mut |b| {
        let BlockKind::Source(s) = &b.kind else { return };
        if ids.contains(&s.id.as_str()) {
            let d = Diagnostic::error(s.id_span.clone(), format!("the source `{}` is declared already", s.id));
            out.push(d.help("give each source its own id"));
        } else if !s.id.is_empty() {
            ids.push(&s.id);
        }
        source(s, out);
    });
}

fn source(s: &Source, out: &mut Vec<Diagnostic>) {
    for f in &s.fields {
        let key = f.key.as_deref().unwrap_or_default();
        match FIELDS.iter().find(|field| field.name == key) {
            Some(def) => field(key, def.kind, def.example, &f.value, out),
            None => {
                let keys: Vec<String> = FIELDS.iter().map(|f| format!("`{}`", f.name)).collect();
                let d = Diagnostic::error(f.span.clone(), format!("a source has no field `{key}`"));
                out.push(d.help(format!("its fields are {}", keys.join(", "))));
            }
        }
    }
    for key in REQUIRED {
        if !s.fields.iter().any(|f| f.key.as_deref() == Some(key)) && !s.id.is_empty() {
            let example = FIELDS.iter().find(|f| f.name == *key).expect("a field").example;
            let d = Diagnostic::error(s.id_span.clone(), format!("the source `{}` has no `{key}`", s.id));
            out.push(d.help(format!("add `{example}`")));
        }
    }
}

fn field(key: &str, kind: FieldKind, example: &str, v: &Value, out: &mut Vec<Diagnostic>) {
    let what = match kind {
        FieldKind::Type => "a type of work",
        FieldKind::Text => "text",
        FieldKind::String => "a string",
        FieldKind::Number => "a whole number",
        FieldKind::Names => "a list of names",
    };
    let wrong = || Diagnostic::error(v.span.clone(), format!("`{key}` is {what}")).help(format!("write `{example}`"));
    match (kind, &v.kind) {
        (FieldKind::Type, ValueKind::Name(t)) if !TYPES.contains(&t.as_str()) => {
            let types: Vec<String> = TYPES.iter().map(|t| format!("`{t}`")).collect();
            let d = Diagnostic::error(v.span.clone(), format!("`{t}` isn't a type of work"));
            out.push(d.help(format!("the types are {}", types.join(", "))));
        }
        (FieldKind::Text, ValueKind::Format(inlines)) => formatted(inlines, "a source's text refers to nothing", out),
        (FieldKind::Names, ValueKind::List(names)) => names.iter().for_each(|n| name(n, out)),
        (FieldKind::Number, ValueKind::Number(n)) if crate::args::whole(n).is_some() => {}
        (FieldKind::Type, ValueKind::Name(_)) | (FieldKind::Text | FieldKind::String, ValueKind::Str(_)) => {}
        _ => out.push(wrong()),
    }
}

/// The names a `@person(…)` holds, each a string; `family` is required.
pub const PERSON_NAMES: &[&str] = &["given", "middle", "family"];

/// `@person(given=…, middle=…, family=…)` or `@org("…")`.
fn name(v: &Value, out: &mut Vec<Diagnostic>) {
    let is_str = |a: &Arg| matches!(a.value.kind, ValueKind::Str(_));
    match &v.kind {
        ValueKind::Call { name, args } if name == "person" => {
            for a in args {
                let known = a.key.as_deref().is_some_and(|k| PERSON_NAMES.contains(&k));
                if !known || !is_str(a) {
                    let d = Diagnostic::error(a.span.clone(), "a person's names are `given`, `middle` and `family`");
                    out.push(d.help("write `@person(given=\"Ada\", family=\"Lovelace\")`"));
                }
            }
            if !args.iter().any(|a| a.key.as_deref() == Some("family")) {
                let d = Diagnostic::error(v.span.clone(), "a person has a `family` name");
                out.push(d.help("write `@person(given=\"Ada\", family=\"Lovelace\")`"));
            }
        }
        ValueKind::Call { name, args } if name == "org" => {
            if !matches!(args.as_slice(), [a] if a.key.is_none() && is_str(a)) {
                let d = Diagnostic::error(v.span.clone(), "an organization is its name, as a string");
                out.push(d.help("write `@org(\"Royal Society\")`"));
            }
        }
        _ => {
            let d = Diagnostic::error(v.span.clone(), "a name is `@person(…)` or `@org(…)`");
            out.push(d.help("write `@person(given=\"Ada\", family=\"Lovelace\")` or `@org(\"Royal Society\")`"));
        }
    }
}

/// `@format(…)` text: no references, citations or footnotes in it, each an
/// error saying `what`.
pub(crate) fn formatted(inlines: &[Inline], what: &str, out: &mut Vec<Diagnostic>) {
    for i in inlines {
        match &i.kind {
            InlineKind::Ref(_) | InlineKind::Cite(_) | InlineKind::FootnoteRef(_) => {
                let d = Diagnostic::error(i.span.clone(), what);
                out.push(d.help("remove the reference, citation or footnote"));
            }
            _ => formatted(i.children(), what, out),
        }
    }
}

#[cfg(test)]
mod tests {
    /// The errors in `src` (nothing cites these sources: a warning each).
    fn errors(src: &str) -> Vec<(String, String)> {
        let analysis = crate::analyze(src);
        let errors = analysis.diagnostics().iter().filter(|d| d.is_error());
        errors.map(|d| (src[d.span.clone()].to_owned(), d.message.clone())).collect()
    }

    fn found(src: &str) -> Vec<(bool, String, String)> {
        let analysis = crate::analyze(src);
        analysis
            .diagnostics()
            .iter()
            .map(|d| (d.is_error(), src[d.span.clone()].to_owned(), d.message.clone()))
            .collect()
    }

    #[test]
    fn a_complete_source_is_clean() {
        let src = "@source(knuth84, type=book, title=@format(The *TeX*book), year=1984,\n  \
                   authors=[@person(given=\"Donald\", middle=\"E.\", family=\"Knuth\"), @org(\"AMS\")],\n  \
                   publisher=\"Addison-Wesley\", pages=\"1–483\")\n\nText.";
        assert_eq!(errors(src), []);
    }

    #[test]
    fn fields_are_known_and_of_their_kind() {
        let src = "@source(a, type=novel, title=\"T\", year=\"1984\", color=\"red\", publisher=@format(X))";
        assert_eq!(
            errors(src),
            [
                ("novel".into(), "`novel` isn't a type of work".into()),
                ("\"1984\"".into(), "`year` is a whole number".into()),
                ("color=\"red\"".into(), "a source has no field `color`".into()),
                ("@format(X)".into(), "`publisher` is a string".into()),
            ]
        );
        for year in ["-1984", "19.5", "4294967296"] {
            let src = format!("@source(a, type=book, title=\"T\", year={year})");
            assert_eq!(errors(&src), [(year.to_owned(), "`year` is a whole number".to_owned())]);
        }
        assert_eq!(
            errors("@source(a, title=\"T\")\n@source(a, type=book)"),
            [
                ("a".into(), "the source `a` has no `type`".into()),
                ("a".into(), "the source `a` is declared already".into()),
                ("a".into(), "the source `a` has no `title`".into()),
            ]
        );
    }

    #[test]
    fn a_sources_text_refers_to_nothing() {
        let src =
            "@source(a, type=book, title=@format(A *@cite(a, page=\"2\")* @ref(x)[^n]), container=@format(@cite(a)))";
        let refused = |at: &str| (at.to_owned(), "a source's text refers to nothing".to_owned());
        assert_eq!(errors(src), ["@cite(a, page=\"2\")", "@ref(x)", "[^n]", "@cite(a)"].map(refused));
    }

    #[test]
    fn names_are_people_or_organizations() {
        let src = "@source(a, type=book, title=@format(See @ref(x)),\n  \
                   authors=[@person(given=\"A\"), @person(family=\"B\", nick=\"b\"), @org(name=\"C\"), \"D\"])";
        assert_eq!(
            errors(src),
            [
                ("@ref(x)".into(), "a source's text refers to nothing".into()),
                ("@person(given=\"A\")".into(), "a person has a `family` name".into()),
                ("nick=\"b\"".into(), "a person's names are `given`, `middle` and `family`".into()),
                ("@org(name=\"C\")".into(), "an organization is its name, as a string".into()),
                ("\"D\"".into(), "a name is `@person(…)` or `@org(…)`".into()),
            ]
        );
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

    #[test]
    fn each_fields_example_is_valid_and_the_tables_are_shared() {
        use super::{FIELDS, PERSON_NAMES, REQUIRED, TYPES};
        for f in FIELDS {
            let fields = if REQUIRED.contains(&f.name) { String::new() } else { format!(", {}", f.example) };
            let src = format!("@source(x, type=book, title=\"T\"{fields})\n\n@cite(x)");
            assert!(errors(&src).is_empty(), "{}: {:?}", f.name, errors(&src));
            assert!(f.example.starts_with(&format!("{}=", f.name)), "{}", f.name);
        }
        assert!(REQUIRED.iter().all(|r| FIELDS.iter().any(|f| f.name == *r)));
        assert_eq!(PERSON_NAMES, ["given", "middle", "family"]);
        assert!(TYPES.contains(&"book"));
    }
}
