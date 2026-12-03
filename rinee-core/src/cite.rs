//! Citations set in a citation style: the processor the editor and the PDF
//! share. The document says what is cited and where; the style, chosen by
//! the front matter's `citation-style`, numbers the sources and writes each
//! citation and each entry of the list. Only cited sources are listed.
//!
//! IEEE is the style written so far: sources are numbered in the order they
//! are first cited, a citation reads `[1]`, `[1], [3]` or `[1]–[3]` (with
//! `[1, p. 12]` for where in a source), and the list is in that order.

use std::collections::HashMap;

use crate::front_matter::CitationStyle;
use rinc::ast::{BlockKind, Document, Inline, InlineKind, Source, Value, ValueKind, each_block, each_inline};

/// What the style makes of a document's citations.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bibliography {
    /// How each citation reads, by where it starts in the source.
    pub citations: HashMap<usize, String>,
    /// The cited sources, in the style's order.
    pub entries: Vec<Entry>,
}

/// An entry of the list of sources.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// The source's id.
    pub id: String,
    /// What starts the entry: `[1]`.
    pub label: String,
    /// The entry, in text with its styles (spans are those of the source's
    /// `@format` text, or empty).
    pub text: Vec<Inline>,
}

impl Bibliography {
    /// What it reads as, wherever its citations stand: each citation in
    /// order, and the entries without their source places. Equal when an
    /// edit changed nothing a reader sees of it.
    pub fn reading(&self) -> String {
        fn unplaced(inlines: &mut [Inline]) {
            for i in inlines {
                i.span = 0..0;
                if let InlineKind::Code { content, .. } | InlineKind::Math { content, .. } = &mut i.kind {
                    *content = 0..0;
                }
                unplaced(i.children_mut());
            }
        }
        let mut cites: Vec<(&usize, &String)> = self.citations.iter().collect();
        cites.sort();
        let mut entries = self.entries.clone();
        entries.iter_mut().for_each(|e| unplaced(&mut e.text));
        let cites: Vec<&String> = cites.into_iter().map(|(_, c)| c).collect();
        format!("{cites:?} {entries:?}")
    }
}

/// The document's citations and list, set in its citation style.
pub fn bibliography(doc: &Document) -> Bibliography {
    let CitationStyle::Ieee = crate::front_matter::citation_style_of(doc);
    let mut sources: HashMap<&str, &Source> = HashMap::new();
    each_block(&doc.blocks, &mut |b| {
        if let BlockKind::Source(s) = &b.kind {
            sources.entry(&s.id).or_insert(s);
        }
    });
    // Numbered as first cited.
    let mut numbers: HashMap<&str, usize> = HashMap::new();
    let mut order: Vec<&Source> = Vec::new();
    let mut citations = HashMap::new();
    each_inline(&doc.blocks, &mut |i| {
        let InlineKind::Cite(cited) = &i.kind else { return };
        let mut parts: Vec<(Option<usize>, Option<String>)> = cited
            .iter()
            .map(|c| {
                let n = sources.get(c.source.as_str()).map(|&s| {
                    *numbers.entry(&s.id).or_insert_with(|| {
                        order.push(s);
                        order.len()
                    })
                });
                (n, locator(&c.args))
            })
            .collect();
        parts.sort_by_key(|(n, _)| n.unwrap_or(usize::MAX));
        citations.insert(i.span.start, ieee_citation(&parts));
    });
    let entries = order
        .iter()
        .enumerate()
        .map(|(n, s)| Entry { id: s.id.clone(), label: format!("[{}]", n + 1), text: ieee_entry(s) })
        .collect();
    Bibliography { citations, entries }
}

/// The declared sources whose ids hold `prefix` (those starting with it
/// first), each with its title: what typing a citation may complete.
pub fn suggestions(doc: &Document, prefix: &str) -> Vec<(String, String)> {
    let prefix = prefix.to_ascii_lowercase();
    let mut found: Vec<(bool, String, String)> = Vec::new();
    each_block(&doc.blocks, &mut |b| {
        let BlockKind::Source(s) = &b.kind else { return };
        let id = s.id.to_ascii_lowercase();
        if s.id.is_empty() || !id.contains(&prefix) || found.iter().any(|f| f.1 == s.id) {
            return;
        }
        let title = text_of(s, "title").map(|t| rinc::ast::plain_text(&t)).unwrap_or_default();
        found.push((!id.starts_with(&prefix), s.id.clone(), title));
    });
    found.sort();
    found.into_iter().map(|(_, id, title)| (id, title)).collect()
}

/// Where in a source a citation points: `p. 12`, `ch. 3`, `Sec. 2.1`.
fn locator(args: &[rinc::ast::Arg]) -> Option<String> {
    args.iter().find_map(|a| {
        let ValueKind::Str(at) = &a.value.kind else { return None };
        let prefix = match a.key.as_deref()? {
            "page" => "p.",
            "chapter" => "ch.",
            "section" => "Sec.",
            _ => return None,
        };
        Some(format!("{prefix} {at}"))
    })
}

/// `[1]`, `[1], [3]`, `[1]–[3]` for three or more in a row, `[2, p. 5]`;
/// `[?]` for a source that isn't declared.
fn ieee_citation(parts: &[(Option<usize>, Option<String>)]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < parts.len() {
        let (n, at) = &parts[i];
        let Some(n) = n else {
            out.push("[?]".into());
            i += 1;
            continue;
        };
        if let Some(at) = at {
            out.push(format!("[{n}, {at}]"));
            i += 1;
            continue;
        }
        let run = parts[i..].iter().enumerate().take_while(|(k, (m, at))| *m == Some(n + k) && at.is_none()).count();
        if run >= 3 {
            out.push(format!("[{n}]–[{}]", n + run - 1));
            i += run;
        } else {
            out.push(format!("[{n}]"));
            i += 1;
        }
    }
    out.join(", ")
}

fn text(s: impl Into<String>) -> Inline {
    Inline { kind: InlineKind::Text(s.into()), span: 0..0 }
}

fn italic(inlines: Vec<Inline>) -> Inline {
    Inline { kind: InlineKind::Emph(inlines), span: 0..0 }
}

fn field<'a>(s: &'a Source, key: &str) -> Option<&'a Value> {
    s.fields.iter().find(|f| f.key.as_deref() == Some(key)).map(|f| &f.value)
}

/// A string or `@format` field as text.
fn text_of(s: &Source, key: &str) -> Option<Vec<Inline>> {
    match &field(s, key)?.kind {
        ValueKind::Str(t) => Some(vec![text(t.clone())]),
        ValueKind::Format(inlines) => Some(inlines.clone()),
        ValueKind::Number(n) => Some(vec![text(n.to_string())]),
        _ => None,
    }
}

fn string_of(s: &Source, key: &str) -> Option<String> {
    match &field(s, key)?.kind {
        ValueKind::Str(t) => Some(t.clone()),
        ValueKind::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// A person as IEEE writes one: initials, then the family name
/// (`D. E. Knuth`); an organization by its name.
fn ieee_name(v: &Value) -> Option<String> {
    let ValueKind::Call { name, args } = &v.kind else { return None };
    let arg = |key: Option<&str>| {
        args.iter().find(|a| a.key.as_deref() == key).and_then(|a| match &a.value.kind {
            ValueKind::Str(s) => Some(s.as_str()),
            _ => None,
        })
    };
    match name.as_str() {
        "org" => arg(None).map(str::to_owned),
        "person" => {
            let initials = |n: &str| {
                n.split_whitespace()
                    .map(|w| {
                        w.split('-')
                            .filter_map(|p| p.chars().next())
                            .map(|c| format!("{c}."))
                            .collect::<Vec<_>>()
                            .join("-")
                    })
                    .collect::<Vec<_>>()
            };
            let mut parts: Vec<String> = Vec::new();
            for key in ["given", "middle"] {
                parts.extend(arg(Some(key)).map(initials).unwrap_or_default());
            }
            parts.push(arg(Some("family"))?.to_owned());
            Some(parts.join(" "))
        }
        _ => None,
    }
}

/// `A`, `A and B`, `A, B, and C`; more than six: `A et al.`
fn ieee_names(s: &Source, key: &str) -> Option<String> {
    let ValueKind::List(items) = &field(s, key)?.kind else { return None };
    let names: Vec<String> = items.iter().filter_map(ieee_name).collect();
    Some(match names.as_slice() {
        [] => return None,
        [a] => a.clone(),
        [a, b] => format!("{a} and {b}"),
        more if more.len() > 6 => format!("{} et al.", more[0]),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    })
}

/// A number as an edition: `2` is `2nd ed.`; anything else is as written.
fn edition(e: &str) -> String {
    match e.parse::<u32>() {
        Ok(n) => {
            let suffix = match (n % 10, n % 100) {
                (1, x) if x != 11 => "st",
                (2, x) if x != 12 => "nd",
                (3, x) if x != 13 => "rd",
                _ => "th",
            };
            format!("{n}{suffix} ed.")
        }
        Err(_) => format!("{e} ed."),
    }
}

/// `pp. 12–19` for a range, `p. 12` for one page.
fn pages(p: &str) -> String {
    if p.contains(['-', '–', ',']) { format!("pp. {p}") } else { format!("p. {p}") }
}

/// A part of an entry: written as it is, or a title in quotation marks
/// (which take the punctuation after it inside).
enum Part {
    Plain(Vec<Inline>),
    Quoted(Vec<Inline>),
}

/// The entry for `s` in the document's citation style, whether cited or
/// not: what the Source Manager shows of it.
pub fn entry(doc: &Document, s: &Source) -> Vec<Inline> {
    let CitationStyle::Ieee = crate::front_matter::citation_style_of(doc);
    ieee_entry(s)
}

/// The entry for `s`: its parts joined by commas, ended by a period.
fn ieee_entry(s: &Source) -> Vec<Inline> {
    let plain = |t: String| Part::Plain(vec![text(t)]);
    let kind = match &field(s, "type").map(|v| &v.kind) {
        Some(ValueKind::Name(t)) => t.as_str(),
        _ => "misc",
    };
    let mut parts: Vec<Part> = Vec::new();
    parts.extend(ieee_names(s, "authors").map(plain));
    let title = text_of(s, "title").unwrap_or_default();
    let container = text_of(s, "container").map(|c| vec![italic(c)]);
    let publishing = match (string_of(s, "place"), string_of(s, "publisher")) {
        (Some(place), Some(publisher)) => Some(format!("{place}: {publisher}")),
        (place, publisher) => place.or(publisher),
    };
    let year = string_of(s, "year");
    let editors = ieee_names(s, "editors").map(|e| {
        let several = matches!(&field(s, "editors").map(|v| &v.kind), Some(ValueKind::List(l)) if l.len() > 1);
        format!("{e}, {}", if several { "Eds." } else { "Ed." })
    });
    let book_like = matches!(kind, "book");
    if book_like {
        parts.push(Part::Plain(vec![italic(title)]));
    } else {
        parts.push(Part::Quoted(title));
    }
    match kind {
        "book" => {
            parts.extend(editors.map(plain));
            parts.extend(string_of(s, "edition").map(|e| plain(edition(&e))));
            parts.extend(publishing.map(plain));
            parts.extend(year.map(plain));
        }
        "article" => {
            parts.extend(container.map(Part::Plain));
            parts.extend(string_of(s, "volume").map(|v| plain(format!("vol. {v}"))));
            parts.extend(string_of(s, "issue").map(|i| plain(format!("no. {i}"))));
            parts.extend(string_of(s, "pages").map(|p| plain(pages(&p))));
            parts.extend(year.map(plain));
        }
        "chapter" | "paper" => {
            if let Some(mut c) = container {
                c.insert(0, text("in "));
                parts.push(Part::Plain(c));
            }
            parts.extend(editors.map(plain));
            parts.extend(string_of(s, "edition").map(|e| plain(edition(&e))));
            parts.extend(publishing.map(plain));
            parts.extend(year.map(plain));
            parts.extend(string_of(s, "pages").map(|p| plain(pages(&p))));
        }
        "report" | "thesis" => {
            parts.extend(publishing.map(plain));
            parts.push(plain(if kind == "report" { "Tech. Rep.".into() } else { "Thesis".into() }));
            parts.extend(year.map(plain));
        }
        _ => {
            parts.extend(container.map(Part::Plain));
            parts.extend(publishing.map(plain));
            parts.extend(year.map(plain));
        }
    }
    parts.extend(string_of(s, "doi").map(|d| plain(format!("doi: {d}"))));
    let mut out = join(parts);
    if let Some(isbn) = string_of(s, "isbn") {
        out.push(text(format!(" ISBN: {isbn}.")));
    }
    if let Some(url) = string_of(s, "url") {
        out.push(text(format!(" [Online]. Available: {url}")));
    }
    out
}

/// The parts with `, ` between them and `.` after the last, a quoted
/// title taking them inside its quotation marks: `“Title,” Journal.`
fn join(parts: Vec<Part>) -> Vec<Inline> {
    let mut out = Vec::new();
    let count = parts.len();
    for (n, part) in parts.into_iter().enumerate() {
        let last = n + 1 == count;
        let after = if last { "." } else { "," };
        match part {
            Part::Quoted(t) => {
                out.push(text("“"));
                out.extend(t);
                out.push(text(format!("{after}”")));
                if !last {
                    out.push(text(" "));
                }
            }
            Part::Plain(t) => {
                let ends_with_period = rinc::ast::plain_text(&t).ends_with('.');
                out.extend(t);
                match (last, ends_with_period) {
                    (true, true) => {}
                    (true, false) => out.push(text(".")),
                    (false, _) => out.push(text(", ")),
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The entry's text, italics between `*`s.
    fn shown(inlines: &[Inline]) -> String {
        inlines
            .iter()
            .map(|i| match &i.kind {
                InlineKind::Emph(c) => format!("*{}*", shown(c)),
                InlineKind::Text(t) => t.clone(),
                _ => rinc::ast::plain_text(std::slice::from_ref(i)),
            })
            .collect()
    }

    fn list(b: &Bibliography) -> Vec<String> {
        b.entries.iter().map(|e| format!("{} {}", e.label, shown(&e.text))).collect()
    }

    const SOURCES: &str = "@source(knuth, type=book, title=\"The TeXbook\", year=1984, publisher=\"Addison-Wesley\",\n  \
        place=\"Reading, MA\", authors=[@person(given=\"Donald\", middle=\"E.\", family=\"Knuth\")])\n\
        @source(lamport, type=article, title=@format(LaTeX: A *document* system), container=\"TUGboat\",\n  \
        volume=\"7\", issue=\"2\", pages=\"95–97\", year=1986,\n  \
        authors=[@person(given=\"Leslie\", family=\"Lamport\"), @org(\"TUG\")])\n\
        @source(unused, type=misc, title=\"Never cited\")\n\
        @source(a, type=misc, title=\"A\")\n@source(b, type=misc, title=\"B\")\n";

    #[test]
    fn sources_are_numbered_as_first_cited_and_only_cited_ones_listed() {
        let src = format!(
            "{SOURCES}\nAs @cite(lamport) and @cite(knuth, page=\"12\") show, @cite(b; knuth; lamport; a)\n\n@references()"
        );
        let analysis = rinc::analyze(src.as_str());
        let doc = analysis.document();
        let b = bibliography(doc);
        let read = |at: &str| b.citations[&src.find(at).unwrap()].clone();
        assert_eq!(read("@cite(lamport)"), "[1]");
        assert_eq!(read("@cite(knuth,"), "[2, p. 12]");
        assert_eq!(read("@cite(b;"), "[1]–[4]", "in number order, a run as a range");
        assert_eq!(
            list(&b),
            [
                "[1] L. Lamport and TUG, “LaTeX: A *document* system,” *TUGboat*, vol. 7, no. 2, pp. 95–97, 1986.",
                "[2] D. E. Knuth, *The TeXbook*, Reading, MA: Addison-Wesley, 1984.",
                "[3] “B.”",
                "[4] “A.”",
            ]
        );
    }

    #[test]
    fn citations_read_in_number_order() {
        let src = format!("{SOURCES}\n@cite(a) @cite(b) @cite(knuth) @cite(knuth; a, chapter=\"2\"; nope)");
        let analysis = rinc::analyze(src.as_str());
        let doc = analysis.document();
        let b = bibliography(doc);
        assert_eq!(b.citations[&src.find("@cite(knuth;").unwrap()], "[1, ch. 2], [3], [?]");
    }

    #[test]
    fn sources_are_suggested_by_id() {
        let analysis = rinc::analyze(SOURCES);
        let doc = analysis.document();
        let ids: Vec<String> = suggestions(doc, "a").into_iter().map(|(id, _)| id).collect();
        assert_eq!(ids, ["a", "lamport"], "starting with it first");
        assert_eq!(suggestions(doc, "knu"), [("knuth".to_owned(), "The TeXbook".to_owned())]);
    }

    #[test]
    fn names_and_editions() {
        let v = |src: &str| {
            let analysis = rinc::analyze(format!("@source(x, type=book, title=\"T\", {src})\n\n@cite(x)"));
            let doc = analysis.document();
            list(&bibliography(doc)).remove(0)
        };
        assert_eq!(
            v("authors=[@person(given=\"Jean-Pierre Marie\", family=\"Serre\")], edition=\"2\""),
            "[1] J.-P. M. Serre, *T*, 2nd ed."
        );
        let seven = "@person(family=\"A\"), @person(family=\"B\"), @person(family=\"C\"), @person(family=\"D\"), \
                     @person(family=\"E\"), @person(family=\"F\"), @person(family=\"G\")";
        assert_eq!(v(&format!("authors=[{seven}], year=2001")), "[1] A et al., *T*, 2001.");
        assert_eq!(v("authors=[@person(family=\"A\"), @person(family=\"B\"), @org(\"C\")]"), "[1] A, B, and C, *T*.");
        assert_eq!(edition("11"), "11th ed.");
        assert_eq!(edition("Rev."), "Rev. ed.");
    }

    #[test]
    fn other_types_of_work() {
        let entry = |src: &str| {
            let analysis = rinc::analyze(format!("{src}\n\n@cite(x)"));
            let doc = analysis.document();
            list(&bibliography(doc)).remove(0)
        };
        assert_eq!(
            entry(
                "@source(x, type=chapter, title=\"Ch\", container=\"Book\", editors=[@person(given=\"Ann\", family=\"Ed\")], publisher=\"P\", year=2000, pages=\"1-9\")"
            ),
            "[1] “Ch,” in *Book*, A. Ed, Ed., P, 2000, pp. 1-9."
        );
        assert_eq!(
            entry("@source(x, type=report, title=\"R\", publisher=\"NASA\", year=1999, doi=\"10.1/x\")"),
            "[1] “R,” NASA, Tech. Rep., 1999, doi: 10.1/x."
        );
        assert_eq!(
            entry("@source(x, type=webpage, title=\"W\", container=\"Site\", url=\"https://w.org\")"),
            "[1] “W,” *Site*. [Online]. Available: https://w.org"
        );
    }
}
