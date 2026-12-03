//! The front matter's keys and values.

use rinc::Diagnostic;

use crate::front_matter::{self as fm, FONT_SIZES, KEYS};
use rinc::ast::Document;

pub(super) fn check(doc: &Document, out: &mut Vec<Diagnostic>) {
    let Some(front) = &doc.front_matter else { return };
    for e in &front.entries {
        let key = e.key.as_str();
        let value = e.value.as_str();
        let at = e.value_span.clone();
        if !KEYS.contains(&key) {
            // The key starts the line; the value ends it.
            let line = at.start - key.len() - 2..at.end;
            let keys: Vec<String> = KEYS.iter().map(|k| format!("`{k}`")).collect();
            out.push(
                Diagnostic::error(line, format!("there is no front matter key `{key}`"))
                    .help(format!("the keys are {}", keys.join(", "))),
            );
            continue;
        }
        if value.is_empty() {
            let line = at.start - key.len() - 1..at.end;
            out.push(Diagnostic::error(line, format!("`{key}` has no value")).help("write one, or remove the line"));
            continue;
        }
        let wrong = |what: &str| Diagnostic::error(at.clone(), format!("`{key}` is {what}"));
        let d = match key {
            "toc" | "numbering" if fm::flag(value).is_none() => Some(wrong("`true` or `false`")),
            "paper" if fm::paper(value).is_none() => Some(wrong("`a4` or `letter`")),
            "citation-style" if rinc::sources::citation_style(value).is_none() => {
                let names: Vec<String> = rinc::sources::CITATION_STYLES.iter().map(|(n, _)| format!("`{n}`")).collect();
                Some(wrong("a citation style").help(format!("the styles are {}", names.join(", "))))
            }
            "fontsize" if fm::font_size(value).is_none() => Some(
                wrong(&format!("a size from {} to {} points", FONT_SIZES.start(), FONT_SIZES.end()))
                    .help("write it as `11pt` or `10.5pt`"),
            ),
            "lang" if !fm::is_language_tag(value) => {
                Some(wrong("a language tag").help("write it as `en`, `de` or `pt-BR`"))
            }
            "lang" if !crate::locale::knows(value) => Some(
                Diagnostic::warning(at.clone(), format!("rinee has no words for `{value}`"))
                    .help("references read in English, as “Figure 1”"),
            ),
            _ => None,
        };
        out.extend(d);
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
    }

    #[test]
    fn a_language_rinee_has_no_words_for_is_a_warning() {
        assert_eq!(found("---\nlang: is\n---\nText"), [(false, "is".into(), "rinee has no words for `is`".into())]);
    }
}
