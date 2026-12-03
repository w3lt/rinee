//! The front matter's language, as far as rinee has words for it; rinc
//! checks the keys and values themselves.

use rinc::Diagnostic;
use rinc::ast::Document;

pub(super) fn check(doc: &Document, out: &mut Vec<Diagnostic>) {
    let Some(front) = &doc.front_matter else { return };
    for e in front.entries.iter().filter(|e| e.key == "lang") {
        let value = e.value.as_str();
        if rinc::front_matter::is_language_tag(value) && !crate::locale::knows(value) {
            out.push(
                Diagnostic::warning(e.value_span.clone(), format!("rinee has no words for `{value}`"))
                    .help("references read in English, as “Figure 1”"),
            );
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
    fn a_tag_rinee_knows_or_that_is_no_tag_gets_no_warning() {
        // (rinc reports `English` as no language tag.)
        assert!(found("---\nlang: de\n---\nText").is_empty());
        assert!(found("---\nlang: English\n---\nText").iter().all(|(e, _, _)| *e));
    }

    #[test]
    fn a_language_rinee_has_no_words_for_is_a_warning() {
        assert_eq!(found("---\nlang: is\n---\nText"), [(false, "is".into(), "rinee has no words for `is`".into())]);
    }
}
