//! Citations formatted outside a PDF, for HTML: the same library and styles
//! Typst uses, so they read as in the PDF.

use std::collections::HashMap;
use std::path::{Component, Path};

use hayagriva::archive::{ArchivedStyle, locales};
use hayagriva::citationberg::{IndependentStyle, LocaleCode, Style};
use hayagriva::{
    BibliographyDriver, BibliographyRequest, BufWriteFormat, CitationItem, CitationRequest, ElemChild, ElemChildren,
};

/// Formatted citations and the bibliography, as HTML.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Citations {
    /// How each cited key reads in the text.
    pub cites: HashMap<String, String>,
    /// The bibliography's entries, in order.
    pub entries: Vec<String>,
    /// Cited keys the bibliography has no entry for.
    pub missing: Vec<String>,
    /// Every key of the bibliography, with how its entry reads in short
    /// ("Knuth 1984 · The TeXbook"), for suggestions.
    pub available: Vec<(String, String)>,
}

/// Formats the citations of `keys`, in the order the text cites them, from
/// the `bibliography` file in `root`. `style` is a name Typst knows or a
/// `.csl` file in `root` (IEEE when none); `lang` picks the terms.
pub fn format_citations(
    root: &Path,
    bibliography: &str,
    style: Option<&str>,
    lang: &str,
    keys: &[String],
) -> Result<Citations, String> {
    let text = read(root, bibliography)?;
    let library = if bibliography.ends_with(".yml") || bibliography.ends_with(".yaml") {
        hayagriva::io::from_yaml_str(&text).map_err(|e| format!("{bibliography}: {e}"))?
    } else {
        hayagriva::io::from_biblatex_str(&text)
            .map_err(|e| format!("{bibliography}: {}", e.first().map_or(String::new(), |e| format!("{e:?}"))))?
    };
    let style = load_style(root, style.unwrap_or("ieee"))?;
    let locales = locales();
    let locale = Some(LocaleCode(lang.to_owned()));
    let mut driver = BibliographyDriver::new();
    let mut order = Vec::new();
    let mut missing = Vec::new();
    for key in keys {
        let Some(entry) = library.get(key) else {
            if !missing.contains(key) {
                missing.push(key.clone());
            }
            continue;
        };
        driver.citation(CitationRequest::new(
            vec![CitationItem::with_entry(entry)],
            &style,
            locale.clone(),
            &locales,
            None,
        ));
        order.push(key.clone());
    }
    let rendered = driver.finish(BibliographyRequest { style: &style, locale, locale_files: &locales });
    let mut available: Vec<(String, String)> = library.iter().map(|e| (e.key().to_owned(), short(e))).collect();
    available.sort();
    let mut out = Citations { missing, available, ..Citations::default() };
    for (key, cite) in order.into_iter().zip(rendered.citations) {
        out.cites.entry(key).or_insert_with(|| html(&cite.citation));
    }
    for item in rendered.bibliography.map(|b| b.items).unwrap_or_default() {
        let first = item.first_field.as_ref().map(|f| html(&ElemChildren(vec![f.clone()])) + " ");
        out.entries.push(first.unwrap_or_default() + &html(&item.content));
    }
    Ok(out)
}

/// An entry in a few words: first author, year and title.
fn short(e: &hayagriva::Entry) -> String {
    let authors = e.authors().unwrap_or_default();
    let who = match authors {
        [] => String::new(),
        [one] => one.name.clone(),
        [first, ..] => format!("{} et al.", first.name),
    };
    let year = e.date().map(|d| d.year.to_string()).unwrap_or_default();
    let head = [who, year].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
    match e.title().map(|t| t.value.to_string()) {
        Some(t) if head.is_empty() => t,
        Some(t) => format!("{head} · {t}"),
        None => head,
    }
}

/// HTML for rendered text whose words, taken from the bibliography file,
/// are escaped (the library writes them as they are).
fn html(children: &ElemChildren) -> String {
    let mut out = String::new();
    let _ = escaped(children).write_buf(&mut out, BufWriteFormat::Html);
    out
}

fn escaped(children: &ElemChildren) -> ElemChildren {
    ElemChildren(children.0.iter().map(escaped_child).collect())
}

fn escaped_child(child: &ElemChild) -> ElemChild {
    let escape = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    match child {
        ElemChild::Text(t) => {
            let mut t = t.clone();
            t.text = escape(&t.text);
            ElemChild::Text(t)
        }
        ElemChild::Elem(e) => {
            let mut e = e.clone();
            e.children = escaped(&e.children);
            ElemChild::Elem(e)
        }
        ElemChild::Link { text, url } => {
            let mut text = text.clone();
            text.text = escape(&text.text);
            if url.starts_with("http://") || url.starts_with("https://") {
                ElemChild::Link { text, url: escape(url) }
            } else {
                ElemChild::Text(text)
            }
        }
        // Typst markup has no meaning in HTML: show it as text.
        ElemChild::Markup(m) => ElemChild::Markup(escape(m)),
        other => other.clone(),
    }
}

/// A style by name, as Typst looks it up first, or else a CSL file.
fn load_style(root: &Path, style: &str) -> Result<IndependentStyle, String> {
    if let Some(named) = ArchivedStyle::by_name(style) {
        return match named.get() {
            Style::Independent(s) => Ok(s),
            Style::Dependent(_) => Err(format!("style {style} can't format HTML citations")),
        };
    }
    if !style.ends_with(".csl") {
        return Err(format!("unknown style: {style}"));
    }
    IndependentStyle::from_xml(&read(root, style)?).map_err(|e| format!("{style}: {e}"))
}

/// Reads a file of the document's folder; paths may not leave it.
fn read(root: &Path, path: &str) -> Result<String, String> {
    let rel = Path::new(path);
    if !rel.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir)) {
        return Err(format!("{path} is outside the document's folder"));
    }
    std::fs::read_to_string(root.join(rel)).map_err(|e| format!("{path}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BIB: &str = "@book{knuth:84, title = {The TeXbook}, author = {Knuth, Donald}, year = {1984}, \
                       publisher = {Addison-Wesley}}\n@article{lamport:86, title = {LaTeX}, \
                       author = {Lamport, Leslie}, year = {1986}, journal = {TUGboat}}";

    fn folder(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("rinee-cite-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("refs.bib"), BIB).unwrap();
        root
    }

    #[test]
    fn citations_read_as_in_the_pdf() {
        let root = folder("read");
        let keys = ["lamport:86", "knuth:84", "lamport:86"].map(str::to_owned);
        let c = format_citations(&root, "refs.bib", None, "en", &keys).unwrap();
        assert_eq!(c.cites["lamport:86"], "[1]");
        assert_eq!(c.cites["knuth:84"], "[2]");
        assert_eq!(c.entries.len(), 2);
        assert!(c.entries[0].starts_with("[1]") && c.entries[0].contains("Lamport"), "{:?}", c.entries);
        assert!(c.entries[1].contains("<span style=\"font-style: italic;\">The TeXbook</span>"), "{:?}", c.entries);

        let c = format_citations(&root, "refs.bib", Some("apa"), "en", &keys[1..2]).unwrap();
        assert_eq!(c.cites["knuth:84"], "(Knuth, 1984)");

        let err = |r: Result<Citations, String>| r.unwrap_err();
        // Unknown keys are listed; the others are still formatted.
        let keys = ["nobody", "knuth:84", "nobody"].map(str::to_owned);
        let c = format_citations(&root, "refs.bib", None, "en", &keys).unwrap();
        assert_eq!((c.missing, c.cites["knuth:84"].as_str()), (vec!["nobody".to_owned()], "[1]"));
        assert_eq!(
            c.available,
            [("knuth:84", "Knuth 1984 · The TeXbook"), ("lamport:86", "Lamport 1986 · LaTeX")]
                .map(|(k, d)| (k.to_owned(), d.to_owned()))
        );
        assert!(err(format_citations(&root, "refs.bib", Some("apaa"), "en", &[])).contains("unknown style: apaa"));
        assert!(err(format_citations(&root, "../refs.bib", None, "en", &[])).contains("outside"));
        assert!(err(format_citations(&root, "none.bib", None, "en", &[])).starts_with("none.bib:"));
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn the_file_cannot_add_markup() {
        let root = folder("markup");
        std::fs::write(
            root.join("evil.bib"),
            "@misc{x, title = {<img src=x onerror=alert(1)>}, author = {A & B}, year = {2020}, \
             url = {javascript:alert(1)}}",
        )
        .unwrap();
        let c = format_citations(&root, "evil.bib", None, "en", &["x".to_owned()]).unwrap();
        let all = c.entries.join("");
        assert!(!all.contains("<img") && !all.contains("javascript:<") && !all.contains("href=\"javascript"), "{all}");
        assert!(all.contains("&lt;img"), "{all}");
        std::fs::remove_dir_all(root).ok();
    }
}
