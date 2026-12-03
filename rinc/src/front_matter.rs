//! The front matter: the keys Rin defines, what each value is, the
//! settings they make, and what is wrong with them. A value that doesn't
//! parse is reported; the setting keeps its default, so a document still
//! reads.

use crate::Diagnostic;
use crate::ast::Document;
use crate::sources::{CITATION_STYLES, CitationStyle, citation_style};

/// What a key's value is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value {
    /// Text, as written.
    Text,
    /// `true` or `false`.
    Flag,
    /// One of [`PAPERS`].
    Paper,
    /// A language tag: `en`, `pt-BR`.
    Language,
    /// A font family's name.
    Font,
    /// A size in points, in [`FONT_SIZES`]: `11pt`, `10.5pt`.
    FontSize,
    /// One of [`CITATION_STYLES`].
    CitationStyle,
}

/// A key of the front matter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    pub name: &'static str,
    pub value: Value,
    /// What it sets.
    pub summary: &'static str,
}

/// Every key the front matter takes, in the order they are listed.
pub const KEYS: &[Key] = &[
    Key { name: "title", value: Value::Text, summary: "the document's title" },
    Key { name: "subtitle", value: Value::Text, summary: "a line under the title" },
    Key { name: "author", value: Value::Text, summary: "who wrote it" },
    Key { name: "date", value: Value::Text, summary: "its date, as written" },
    Key { name: "abstract", value: Value::Text, summary: "a summary set before the text" },
    Key { name: "toc", value: Value::Flag, summary: "a table of contents" },
    Key { name: "numbering", value: Value::Flag, summary: "numbered headings" },
    Key { name: "paper", value: Value::Paper, summary: "the paper size" },
    Key { name: "lang", value: Value::Language, summary: "the language it is written in" },
    Key { name: "font", value: Value::Font, summary: "the text's font family" },
    Key { name: "fontsize", value: Value::FontSize, summary: "the text's size" },
    Key { name: "citation-style", value: Value::CitationStyle, summary: "how citations and sources are written" },
];

/// A paper size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Paper {
    #[default]
    A4,
    Letter,
}

/// The paper sizes, as the front matter names them.
pub const PAPERS: &[(&str, Paper)] = &[("a4", Paper::A4), ("letter", Paper::Letter)];

/// The text sizes Rin takes, in points.
pub const FONT_SIZES: std::ops::RangeInclusive<f32> = 6.0..=24.0;

/// What the front matter sets, each key's value read or its default.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub author: Option<String>,
    pub date: Option<String>,
    pub abstract_: Option<String>,
    pub toc: bool,
    pub numbering: bool,
    pub paper: Paper,
    /// As written; only a language tag is kept.
    pub lang: Option<String>,
    /// As written.
    pub font: Option<String>,
    /// The size as `f32` reads the written decimal (correctly rounded).
    pub font_size: Option<f32>,
    pub citation_style: CitationStyle,
}

/// `true` or `false`.
pub fn flag(value: &str) -> Option<bool> {
    match value {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// `a4` or `letter`.
pub fn paper(value: &str) -> Option<Paper> {
    PAPERS.iter().find(|(name, _)| *name == value).map(|&(_, p)| p)
}

/// A size in points written as `11pt` or `10.5pt`, within [`FONT_SIZES`].
pub fn font_size(value: &str) -> Option<f32> {
    let n = value.strip_suffix("pt")?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let ok = match n.split_once('.') {
        Some((whole, frac)) => digits(whole) && digits(frac),
        None => digits(n),
    };
    let size: f32 = n.parse().ok().filter(|_| ok)?;
    FONT_SIZES.contains(&size).then_some(size)
}

/// Whether `value` is written as a language tag: a language of two or three
/// lower-case letters, then `-` parts such as a region (`pt-BR`).
pub fn is_language_tag(value: &str) -> bool {
    let mut parts = value.split('-');
    let lang = parts.next().unwrap_or("");
    (2..=3).contains(&lang.len())
        && lang.bytes().all(|b| b.is_ascii_lowercase())
        && parts.all(|p| (1..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// The settings of `doc`'s front matter. A key given twice takes its first
/// value.
pub(crate) fn settings(doc: &Document) -> Settings {
    let get = |key: &str| doc.front_matter.as_ref().and_then(|f| f.get(key));
    let text = |key: &str| get(key).map(str::to_owned);
    Settings {
        title: text("title"),
        subtitle: text("subtitle"),
        author: text("author"),
        date: text("date"),
        abstract_: text("abstract"),
        toc: get("toc").and_then(flag).unwrap_or(false),
        numbering: get("numbering").and_then(flag).unwrap_or(false),
        paper: get("paper").and_then(paper).unwrap_or_default(),
        lang: get("lang").filter(|l| is_language_tag(l)).map(str::to_owned),
        font: text("font"),
        font_size: get("fontsize").and_then(font_size),
        citation_style: get("citation-style").and_then(citation_style).unwrap_or_default(),
    }
}

/// Keys Rin doesn't define, keys with no value, and values that aren't
/// what their key takes.
pub(crate) fn check(doc: &Document, out: &mut Vec<Diagnostic>) {
    let Some(front) = &doc.front_matter else { return };
    for e in &front.entries {
        let key = e.key.as_str();
        let value = e.value.as_str();
        let at = e.value_span.clone();
        let Some(k) = KEYS.iter().find(|k| k.name == key) else {
            // The key starts the line; the value ends it.
            let line = at.start - key.len() - 2..at.end;
            let keys: Vec<String> = KEYS.iter().map(|k| format!("`{}`", k.name)).collect();
            out.push(
                Diagnostic::error(line, format!("there is no front matter key `{key}`"))
                    .help(format!("the keys are {}", keys.join(", "))),
            );
            continue;
        };
        if value.is_empty() {
            let line = at.start - key.len() - 1..at.end;
            out.push(Diagnostic::error(line, format!("`{key}` has no value")).help("write one, or remove the line"));
            continue;
        }
        let wrong = |what: &str| Diagnostic::error(at.clone(), format!("`{key}` is {what}"));
        let d = match k.value {
            Value::Flag if flag(value).is_none() => Some(wrong("`true` or `false`")),
            Value::Paper if paper(value).is_none() => {
                let names: Vec<String> = PAPERS.iter().map(|(n, _)| format!("`{n}`")).collect();
                Some(wrong(&names.join(" or ")))
            }
            Value::CitationStyle if citation_style(value).is_none() => {
                let names: Vec<String> = CITATION_STYLES.iter().map(|(n, _)| format!("`{n}`")).collect();
                Some(wrong("a citation style").help(format!("the styles are {}", names.join(", "))))
            }
            Value::FontSize if font_size(value).is_none() => Some(
                wrong(&format!("a size from {} to {} points", FONT_SIZES.start(), FONT_SIZES.end()))
                    .help("write it as `11pt` or `10.5pt`"),
            ),
            Value::Language if !is_language_tag(value) => {
                Some(wrong("a language tag").help("write it as `en`, `de` or `pt-BR`"))
            }
            _ => None,
        };
        out.extend(d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(src: &str) -> Vec<(bool, String, String)> {
        let analysis = crate::analyze(src);
        (analysis.diagnostics().iter())
            .map(|d| (d.is_error(), src[d.span.clone()].to_owned(), d.message.clone()))
            .collect()
    }

    #[test]
    fn values_have_one_spelling() {
        assert_eq!((flag("true"), flag("false"), flag("yes"), flag("True")), (Some(true), Some(false), None, None));
        assert_eq!(font_size("11pt"), Some(11.0));
        assert_eq!(font_size("10.5pt"), Some(10.5));
        for bad in ["11", "11 pt", "50pt", "4pt", "pt", ".5pt", "1e1pt", "-11pt"] {
            assert_eq!(font_size(bad), None, "{bad}");
        }
        assert_eq!((paper("a4"), paper("letter"), paper("A4")), (Some(Paper::A4), Some(Paper::Letter), None));
        assert_eq!((citation_style("ieee"), citation_style("IEEE")), (Some(CitationStyle::Ieee), None));
        for good in ["en", "de", "pt-BR", "zh-Hant-TW", "fil"] {
            assert!(is_language_tag(good), "{good}");
        }
        for bad in ["", "DE", "english", "e", "pt_BR", "pt-"] {
            assert!(!is_language_tag(bad), "{bad}");
        }
    }

    #[test]
    fn settings_are_read_or_left_at_their_default() {
        let a = crate::analyze(
            "---\ntitle: T\ntoc: true\nnumbering: yes\npaper: letter\nlang: pt-BR\nfont: Inter\nfontsize: 10.1pt\n\
             citation-style: ieee\ntitle: Again\n---\nText",
        );
        let s = a.semantics().settings();
        assert_eq!(s.title.as_deref(), Some("T"));
        assert_eq!((s.toc, s.numbering, s.paper), (true, false, Paper::Letter));
        assert_eq!((s.lang.as_deref(), s.font.as_deref()), (Some("pt-BR"), Some("Inter")));
        // Exactly the `f32` the decimal reads as.
        assert_eq!(s.font_size.map(f32::to_bits), Some("10.1".parse::<f32>().unwrap().to_bits()));
        let none = crate::analyze("Text");
        assert_eq!(none.semantics().settings(), &Settings::default());
        let bad = crate::analyze("---\nlang: English\npaper: A4\nfontsize: 30pt\n---\n");
        let s = bad.semantics().settings();
        assert_eq!((s.lang.as_deref(), s.paper, s.font_size), (None, Paper::A4, None));
    }

    #[test]
    fn known_keys_with_valid_values_are_fine() {
        let src = "---\ntitle: T\nsubtitle: S\nauthor: A\ndate: 2026\nabstract: X\ntoc: true\nnumbering: false\n\
                   paper: letter\nlang: de\nfont: Inter\nfontsize: 10.5pt\ncitation-style: ieee\n---\nText";
        assert_eq!(found(src), []);
    }

    #[test]
    fn unknown_keys_and_empty_values_are_errors() {
        let d = found("---\ntitel: T\nauthor:\n---\nText");
        assert_eq!(
            d,
            [
                (true, "titel: T".into(), "there is no front matter key `titel`".into()),
                (true, "author:".into(), "`author` has no value".into()),
            ]
        );
    }

    #[test]
    fn values_are_checked() {
        let d = found("---\ntoc: yes\npaper: A4\nfontsize: 30pt\nlang: English\ncitation-style: apa\n---\nText");
        let spans: Vec<&str> = d.iter().map(|(_, s, _)| s.as_str()).collect();
        assert_eq!(spans, ["yes", "A4", "30pt", "English", "apa"], "{d:?}");
        assert!(d.iter().all(|(e, _, _)| *e));
        assert_eq!(d[1].2, "`paper` is `a4` or `letter`");
    }
}
