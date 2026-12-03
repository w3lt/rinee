//! The document's outline: its top-level headings.

use crate::refs::Numbering;
use rinc::Analysis;
use rinc::ast::{BlockKind, Document, plain_text};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub level: u8,
    pub title: String,
    /// The section number, when headings are numbered.
    pub number: Option<String>,
    /// Where the heading's line starts in the source.
    pub start: usize,
    /// Where its text starts (after the `#` marks).
    pub text_start: usize,
}

/// The headings of `doc`, numbered as in `numbering`.
pub fn outline(doc: &Document, numbering: &Numbering) -> Vec<Entry> {
    doc.blocks
        .iter()
        .filter_map(|b| match &b.kind {
            BlockKind::Heading { level, content, .. } => Some(Entry {
                level: *level,
                title: plain_text(content),
                number: numbering.blocks.get(&b.span.start).cloned(),
                start: b.span.start,
                text_start: content.first().map_or(b.span.end, |i| i.span.start),
            }),
            _ => None,
        })
        .collect()
}

/// Every name a `#anchor` link can use: the headings' labels and slugs.
pub fn anchor_names(analysis: &Analysis) -> std::collections::HashSet<String> {
    let anchors = analysis.semantics().anchors().iter();
    anchors.flat_map(|a| a.label.iter().chain([&a.slug])).cloned().collect()
}

/// Headings to offer for a `#` link being typed: their name (label or
/// slug) and title, in document order, those starting with `prefix` first.
pub fn anchor_suggestions(analysis: &Analysis, prefix: &str) -> Vec<(String, String)> {
    let prefix = prefix.to_lowercase();
    let titles: std::collections::HashMap<usize, String> = (analysis.document().blocks.iter())
        .filter_map(|b| match &b.kind {
            BlockKind::Heading { content, .. } => Some((b.span.start, plain_text(content))),
            _ => None,
        })
        .collect();
    let mut found: Vec<(bool, String, String)> = (analysis.semantics().anchors().iter())
        .filter_map(|a| {
            let name = a.id()?.to_owned();
            let title = titles.get(&a.at).cloned().unwrap_or_default();
            let (n, t) = (name.to_lowercase(), title.to_lowercase());
            if n.starts_with(&prefix) || t.starts_with(&prefix) {
                Some((false, name, title))
            } else if n.contains(&prefix) || t.contains(&prefix) {
                Some((true, name, title))
            } else {
                None
            }
        })
        .collect();
    // Stable: document order within each kind of match.
    found.sort_by_key(|f| f.0);
    found.into_iter().map(|(_, n, t)| (n, t)).collect()
}

/// The entry for the section containing `pos`, if any.
pub fn current(entries: &[Entry], pos: usize) -> Option<usize> {
    entries.iter().rposition(|e| e.start <= pos)
}

/// The document's title: its front matter `title`, else its first heading;
/// what exports name it as (a PDF's title is what a screen reader says
/// first).
pub fn title(doc: &Document) -> Option<String> {
    let title = doc.front_matter.as_ref().and_then(|f| f.get("title")).map(|t| t.trim().to_owned());
    let heading = || {
        doc.blocks.iter().find_map(|b| match &b.kind {
            BlockKind::Heading { content, .. } => Some(plain_text(content).trim().to_owned()),
            _ => None,
        })
    };
    title.filter(|t| !t.is_empty()).or_else(heading).filter(|t| !t.is_empty())
}

/// A file name (without extension) for a document that has none yet: its
/// [`title`], made safe for any file system and kept short.
pub fn file_name(doc: &Document) -> Option<String> {
    let raw = title(doc)?;
    let cleaned: String =
        raw.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { ' ' } else { c }).collect();
    let mut name = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.chars().count() > 60 {
        // At a word boundary where there is one.
        let cut: String = name.chars().take(60).collect();
        name =
            cut.rsplit_once(' ').filter(|(head, _)| head.len() >= 20).map_or(cut.clone(), |(head, _)| head.to_owned());
    }
    // No hidden files, and no trailing dots Windows would drop.
    let name = name.trim_start_matches('.').trim_end_matches(['.', ' ']).to_owned();
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::refs::numbering;

    #[test]
    fn lists_headings_with_numbers() {
        let src = "---\nnumbering: true\n---\n# Intro {#i}\n\ntext\n\n## The *Plan*\n\n::: note\n# Not here\n:::\n";
        let analysis = rinc::analyze(src);
        let doc = analysis.document();
        let o = outline(doc, &numbering(&analysis));
        assert_eq!(o.len(), 2);
        assert_eq!(
            o[0],
            Entry { level: 1, title: "Intro".into(), number: Some("1".into()), start: 24, text_start: 26 }
        );
        assert_eq!((o[1].level, o[1].title.as_str(), o[1].number.as_deref()), (2, "The Plan", Some("1.1")));
        assert_eq!(&src[o[1].text_start..o[1].text_start + 3], "The");
    }

    #[test]
    fn links_find_their_heading() {
        let src = "# Intro {#i}\n\n## Next *steps*, now!\n\n## Next steps now\n\n# Größe & Maße\n";
        let analysis = rinc::analyze(src);
        let at = |s: &str| src.find(s).unwrap();
        let target = |name: &str| analysis.semantics().anchor(name).map(|a| a.at);
        assert_eq!(target("i"), Some(0));
        assert_eq!(target("intro"), Some(0));
        assert_eq!(target("next-steps-now"), Some(at("## Next *")));
        assert_eq!(target("next-steps-now-1"), Some(at("## Next steps now")));
        assert_eq!(target("größe--maße"), Some(at("# Größe")));
        assert_eq!(target("missing"), None);
        let names = anchor_names(&analysis);
        assert!(["i", "intro", "next-steps-now-1"].iter().all(|a| names.contains(*a)) && !names.contains("missing"));
        assert!(names.iter().all(|a| target(a).is_some()));
        let offer = |p: &str| anchor_suggestions(&analysis, p).into_iter().map(|(n, _)| n).collect::<Vec<_>>();
        assert_eq!(offer(""), ["i", "next-steps-now", "next-steps-now-1", "größe--maße"]);
        assert_eq!(offer("in"), ["i"]);
        assert_eq!(offer("now"), ["next-steps-now", "next-steps-now-1"]);
        assert_eq!(anchor_suggestions(&analysis, "ma")[0], ("größe--maße".to_owned(), "Größe & Maße".to_owned()));
    }

    #[test]
    fn finds_the_current_section() {
        let src = "intro\n\n# A\n\nx\n\n# B\n\ny";
        let analysis = rinc::analyze(src);
        let doc = analysis.document();
        let o = outline(doc, &numbering(&analysis));
        assert_eq!(current(&o, 0), None);
        assert_eq!(current(&o, src.find('x').unwrap()), Some(0));
        assert_eq!(current(&o, src.len()), Some(1));
    }

    #[test]
    fn file_names_from_the_title_or_first_heading() {
        let name = |src: &str| file_name(rinc::analyze(src).document());
        assert_eq!(name("---\ntitle: Q3 Report: \"Draft\"\n---\n# Intro"), Some("Q3 Report Draft".into()));
        assert_eq!(name("Text first.\n\n## The *Add-in* / Benchmark\n\n# Later"), Some("The Add-in Benchmark".into()));
        assert_eq!(name("Just text."), None);
        assert_eq!(name("# ...\n"), None);
        let long = name("# A very long heading about the performance of the add-in in Word and Excel on old laptops");
        assert_eq!(long.as_deref(), Some("A very long heading about the performance of the add-in in"));
    }
}
