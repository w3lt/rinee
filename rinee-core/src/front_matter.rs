//! The front matter's settings: which keys there are and what their values
//! mean. A value that doesn't parse is reported by `diagnostics`; whoever
//! reads it here gets the default instead, so the editor keeps working.

use crate::ast::Document;

/// Every key the front matter takes.
pub const KEYS: &[&str] = &[
    "title",
    "subtitle",
    "author",
    "date",
    "abstract",
    "toc",
    "numbering",
    "paper",
    "lang",
    "font",
    "fontsize",
    "citation-style",
];

/// The text sizes the PDF sets, in points.
pub const FONT_SIZES: std::ops::RangeInclusive<f32> = 6.0..=24.0;

/// `true` or `false`.
pub fn flag(value: &str) -> Option<bool> {
    match value {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// `a4` or `letter`.
pub fn paper(value: &str) -> Option<rinpdf::doc::Paper> {
    match value {
        "a4" => Some(rinpdf::doc::Paper::A4),
        "letter" => Some(rinpdf::doc::Paper::Letter),
        _ => None,
    }
}

/// How citations and the list of sources are written: an established
/// standard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CitationStyle {
    /// IEEE: sources numbered as first cited, `[1]`.
    #[default]
    Ieee,
}

/// The citation styles, as the front matter names them.
pub const CITATION_STYLES: &[(&str, CitationStyle)] = &[("ieee", CitationStyle::Ieee)];

/// A citation style's name: `ieee`.
pub fn citation_style(value: &str) -> Option<CitationStyle> {
    CITATION_STYLES.iter().find(|(name, _)| *name == value).map(|&(_, s)| s)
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

fn get<'a>(doc: &'a Document, key: &str) -> Option<&'a str> {
    doc.front_matter.as_ref().and_then(|f| f.get(key))
}

/// Whether the front matter asks for a table of contents.
pub fn toc(doc: &Document) -> bool {
    get(doc, "toc").and_then(flag).unwrap_or(false)
}

/// Whether the front matter asks for numbered headings.
pub fn numbering(doc: &Document) -> bool {
    get(doc, "numbering").and_then(flag).unwrap_or(false)
}

/// The paper the front matter names; A4 by default.
pub fn paper_of(doc: &Document) -> rinpdf::doc::Paper {
    get(doc, "paper").and_then(paper).unwrap_or(rinpdf::doc::Paper::A4)
}

/// The citation style the front matter names; IEEE by default.
pub fn citation_style_of(doc: &Document) -> CitationStyle {
    get(doc, "citation-style").and_then(citation_style).unwrap_or_default()
}

/// The text size the front matter sets, if it sets one.
pub fn font_size_of(doc: &Document) -> Option<f32> {
    get(doc, "fontsize").and_then(font_size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_have_one_spelling() {
        assert_eq!((flag("true"), flag("false"), flag("yes"), flag("True")), (Some(true), Some(false), None, None));
        assert_eq!(font_size("11pt"), Some(11.0));
        assert_eq!(font_size("10.5pt"), Some(10.5));
        for bad in ["11", "11 pt", "50pt", "4pt", "pt", ".5pt", "1e1pt", "-11pt"] {
            assert_eq!(font_size(bad), None, "{bad}");
        }
        assert!(paper("a4").is_some() && paper("letter").is_some() && paper("A4").is_none());
        assert_eq!((citation_style("ieee"), citation_style("IEEE")), (Some(CitationStyle::Ieee), None));
        for good in ["en", "de", "pt-BR", "zh-Hant-TW", "fil"] {
            assert!(is_language_tag(good), "{good}");
        }
        for bad in ["", "DE", "english", "e", "pt_BR", "pt-"] {
            assert!(!is_language_tag(bad), "{bad}");
        }
    }
}
