//! Sources' fields: each known, of its kind, and those a source needs.

use rinc::Diagnostic;

use rinc::ast::{Arg, BlockKind, Document, Inline, InlineKind, Source, Value, ValueKind, each_block};

/// What a field holds.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// One of [`TYPES`].
    Type,
    /// A string, or `@format(…)` for text with markup.
    Text,
    String,
    Number,
    /// A list of `@person(…)` and `@org(…)`.
    Names,
}

/// Each field: its key, what it holds, and how it is written.
const FIELDS: &[(&str, Kind, &str)] = &[
    ("type", Kind::Type, "type=book"),
    ("title", Kind::Text, "title=\"…\""),
    ("authors", Kind::Names, "authors=[@person(given=\"Ada\", family=\"Lovelace\")]"),
    ("editors", Kind::Names, "editors=[@person(given=\"Ada\", family=\"Lovelace\")]"),
    ("year", Kind::Number, "year=1984"),
    ("container", Kind::Text, "container=\"Nature\""),
    ("publisher", Kind::String, "publisher=\"…\""),
    ("place", Kind::String, "place=\"…\""),
    ("edition", Kind::String, "edition=\"2\""),
    ("volume", Kind::String, "volume=\"12\""),
    ("issue", Kind::String, "issue=\"3\""),
    ("pages", Kind::String, "pages=\"12–19\""),
    ("doi", Kind::String, "doi=\"10.1000/xyz\""),
    ("isbn", Kind::String, "isbn=\"…\""),
    ("url", Kind::String, "url=\"https://…\""),
];

/// The kinds of work a source is.
const TYPES: &[&str] = &["article", "book", "chapter", "paper", "report", "thesis", "webpage", "misc"];

/// The fields every source has.
const REQUIRED: &[&str] = &["type", "title"];

pub(super) fn check(doc: &Document, out: &mut Vec<Diagnostic>) {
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
        match FIELDS.iter().find(|(k, ..)| *k == key) {
            Some(&(_, kind, example)) => field(key, kind, example, &f.value, out),
            None => {
                let keys: Vec<String> = FIELDS.iter().map(|(k, ..)| format!("`{k}`")).collect();
                let d = Diagnostic::error(f.span.clone(), format!("a source has no field `{key}`"));
                out.push(d.help(format!("its fields are {}", keys.join(", "))));
            }
        }
    }
    for key in REQUIRED {
        if !s.fields.iter().any(|f| f.key.as_deref() == Some(key)) && !s.id.is_empty() {
            let (_, _, example) = FIELDS.iter().find(|(k, ..)| k == key).expect("a field");
            let d = Diagnostic::error(s.id_span.clone(), format!("the source `{}` has no `{key}`", s.id));
            out.push(d.help(format!("add `{example}`")));
        }
    }
}

fn field(key: &str, kind: Kind, example: &str, v: &Value, out: &mut Vec<Diagnostic>) {
    let what = match kind {
        Kind::Type => "a type of work",
        Kind::Text => "text",
        Kind::String => "a string",
        Kind::Number => "a number",
        Kind::Names => "a list of names",
    };
    let wrong = || Diagnostic::error(v.span.clone(), format!("`{key}` is {what}")).help(format!("write `{example}`"));
    match (kind, &v.kind) {
        (Kind::Type, ValueKind::Name(t)) if !TYPES.contains(&t.as_str()) => {
            let types: Vec<String> = TYPES.iter().map(|t| format!("`{t}`")).collect();
            let d = Diagnostic::error(v.span.clone(), format!("`{t}` isn't a type of work"));
            out.push(d.help(format!("the types are {}", types.join(", "))));
        }
        (Kind::Text, ValueKind::Format(inlines)) => formatted(inlines, out),
        (Kind::Names, ValueKind::List(names)) => names.iter().for_each(|n| name(n, out)),
        (Kind::Type, ValueKind::Name(_))
        | (Kind::Text | Kind::String, ValueKind::Str(_))
        | (Kind::Number, ValueKind::Number(_)) => {}
        _ => out.push(wrong()),
    }
}

/// `@person(given=…, middle=…, family=…)` or `@org("…")`.
fn name(v: &Value, out: &mut Vec<Diagnostic>) {
    let is_str = |a: &Arg| matches!(a.value.kind, ValueKind::Str(_));
    match &v.kind {
        ValueKind::Call { name, args } if name == "person" => {
            for a in args {
                let known = matches!(a.key.as_deref(), Some("given" | "middle" | "family"));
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

/// `@format(…)` text: no references or footnotes in it.
fn formatted(inlines: &[Inline], out: &mut Vec<Diagnostic>) {
    for i in inlines {
        match &i.kind {
            InlineKind::Ref(_) | InlineKind::Cite(_) | InlineKind::FootnoteRef(_) => {
                let d = Diagnostic::error(i.span.clone(), "a source's text refers to nothing");
                out.push(d.help("remove the reference, citation or footnote"));
            }
            _ => formatted(i.children(), out),
        }
    }
}

#[cfg(test)]
mod tests {
    /// The errors in `src` (nothing cites these sources: a warning each).
    fn found(src: &str) -> Vec<(String, String)> {
        let analysis = rinc::analyze(src);
        let errors = super::super::check(&analysis).into_iter().filter(rinc::Diagnostic::is_error);
        errors.map(|d| (src[d.span.clone()].to_owned(), d.message)).collect()
    }

    #[test]
    fn a_complete_source_is_clean() {
        let src = "@source(knuth84, type=book, title=@format(The *TeX*book), year=1984,\n  \
                   authors=[@person(given=\"Donald\", middle=\"E.\", family=\"Knuth\"), @org(\"AMS\")],\n  \
                   publisher=\"Addison-Wesley\", pages=\"1–483\")\n\nText.";
        assert_eq!(found(src), []);
    }

    #[test]
    fn fields_are_known_and_of_their_kind() {
        let src = "@source(a, type=novel, title=\"T\", year=\"1984\", color=\"red\", publisher=@format(X))";
        assert_eq!(
            found(src),
            [
                ("novel".into(), "`novel` isn't a type of work".into()),
                ("\"1984\"".into(), "`year` is a number".into()),
                ("color=\"red\"".into(), "a source has no field `color`".into()),
                ("@format(X)".into(), "`publisher` is a string".into()),
            ]
        );
        assert_eq!(
            found("@source(a, title=\"T\")\n@source(a, type=book)"),
            [
                ("a".into(), "the source `a` has no `type`".into()),
                ("a".into(), "the source `a` is declared already".into()),
                ("a".into(), "the source `a` has no `title`".into()),
            ]
        );
    }

    #[test]
    fn names_are_people_or_organizations() {
        let src = "@source(a, type=book, title=@format(See @ref(x)),\n  \
                   authors=[@person(given=\"A\"), @person(family=\"B\", nick=\"b\"), @org(name=\"C\"), \"D\"])";
        assert_eq!(
            found(src),
            [
                ("@ref(x)".into(), "a source's text refers to nothing".into()),
                ("@person(given=\"A\")".into(), "a person has a `family` name".into()),
                ("nick=\"b\"".into(), "a person's names are `given`, `middle` and `family`".into()),
                ("@org(name=\"C\")".into(), "an organization is its name, as a string".into()),
                ("\"D\"".into(), "a name is `@person(…)` or `@org(…)`".into()),
            ]
        );
    }
}
