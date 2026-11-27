//! The document's outline: its top-level headings.

use crate::ast::{BlockKind, Document, plain_text};
use crate::refs::Numbering;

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

/// The heading a link to `#anchor` goes to: the one labelled `anchor`, or
/// else the one whose slug it is (`## Next steps` is `#next-steps`; repeats
/// take `-1`, `-2`, as on GitHub). Returns where the heading starts.
pub fn anchor_target(doc: &Document, anchor: &str) -> Option<usize> {
    let anchor = anchor.strip_prefix('#')?;
    let headings = || {
        doc.blocks.iter().filter_map(|b| match &b.kind {
            BlockKind::Heading { content, label, .. } => Some((b.span.start, content, label)),
            _ => None,
        })
    };
    if let Some((start, ..)) = headings().find(|(_, _, l)| l.as_deref() == Some(anchor)) {
        return Some(start);
    }
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (start, content, _) in headings() {
        let base = slug(&plain_text(content));
        let n = seen.entry(base.clone()).or_insert(0);
        let slug = if *n == 0 { base } else { format!("{base}-{n}") };
        *n += 1;
        if slug == anchor {
            return Some(start);
        }
    }
    None
}

/// A heading's text as GitHub makes it an anchor: lower case, spaces as
/// hyphens, punctuation dropped.
pub fn slug(text: &str) -> String {
    text.trim()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            '-' | '_' => Some(c),
            c if c.is_alphanumeric() => Some(c),
            _ => None,
        })
        .flat_map(char::to_lowercase)
        .collect()
}

/// The entry for the section containing `pos`, if any.
pub fn current(entries: &[Entry], pos: usize) -> Option<usize> {
    entries.iter().rposition(|e| e.start <= pos)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;
    use crate::refs::numbering;

    #[test]
    fn lists_headings_with_numbers() {
        let src = "# Intro {#i}\n\ntext\n\n## The *Plan*\n\n::: note\n# Not here\n:::\n";
        let doc = parse(src);
        let o = outline(&doc, &numbering(&doc));
        assert_eq!(o.len(), 2);
        assert_eq!(o[0], Entry { level: 1, title: "Intro".into(), number: Some("1".into()), start: 0, text_start: 2 });
        assert_eq!((o[1].level, o[1].title.as_str(), o[1].number.as_deref()), (2, "The Plan", Some("1.1")));
        assert_eq!(&src[o[1].text_start..o[1].text_start + 3], "The");
    }

    #[test]
    fn links_find_their_heading() {
        let src = "# Intro {#i}\n\n## Next *steps*, now!\n\n## Next steps now\n\n# Größe & Maße\n";
        let doc = parse(src);
        let at = |s: &str| src.find(s).unwrap();
        assert_eq!(slug("Next steps, now!"), "next-steps-now");
        assert_eq!(anchor_target(&doc, "#i"), Some(0));
        assert_eq!(anchor_target(&doc, "#intro"), Some(0));
        assert_eq!(anchor_target(&doc, "#next-steps-now"), Some(at("## Next *")));
        assert_eq!(anchor_target(&doc, "#next-steps-now-1"), Some(at("## Next steps now")));
        assert_eq!(anchor_target(&doc, "#größe--maße"), Some(at("# Größe")));
        assert_eq!(anchor_target(&doc, "#missing"), None);
        assert_eq!(anchor_target(&doc, "intro"), None);
    }

    #[test]
    fn finds_the_current_section() {
        let src = "intro\n\n# A\n\nx\n\n# B\n\ny";
        let doc = parse(src);
        let o = outline(&doc, &numbering(&doc));
        assert_eq!(current(&o, 0), None);
        assert_eq!(current(&o, src.find('x').unwrap()), Some(0));
        assert_eq!(current(&o, src.len()), Some(1));
    }
}
