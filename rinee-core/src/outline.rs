//! The document's outline: its top-level headings.

use crate::ast::{BlockKind, Document, Inline, InlineKind, plain_text};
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
    let labelled = doc.blocks.iter().find_map(|b| match &b.kind {
        BlockKind::Heading { label: Some(l), .. } if l == anchor => Some(b.span.start),
        _ => None,
    });
    labelled
        .or_else(|| slugs(doc).into_iter().find(|(_, s)| s == anchor).map(|(start, _)| start))
        .or_else(|| html_anchors(doc).into_iter().find(|(_, n)| n == anchor).map(|(start, _)| start))
}

/// Each `<a name="…"></a>`, and the heading a link to it goes to: the
/// one it is in, or else the next, as a reader sees it there.
fn html_anchors(doc: &Document) -> Vec<(usize, String)> {
    fn names(inlines: &[Inline], out: &mut Vec<String>) {
        for i in inlines {
            match &i.kind {
                InlineKind::Anchor(name) => out.push(name.clone()),
                _ => names(i.children(), out),
            }
        }
    }
    let mut found = Vec::new();
    for (n, b) in doc.blocks.iter().enumerate() {
        let mut here = Vec::new();
        crate::edit::each_inlines(std::slice::from_ref(b), &mut |i| names(i, &mut here));
        if here.is_empty() {
            continue;
        }
        let heading = doc.blocks[n..].iter().find(|b| matches!(b.kind, BlockKind::Heading { .. }));
        if let Some(h) = heading {
            found.extend(here.into_iter().map(|name| (h.span.start, name)));
        }
    }
    found
}

/// Every name a `#anchor` link can use: the headings' labels and slugs.
pub fn anchors(doc: &Document) -> std::collections::HashSet<String> {
    let labels = doc.blocks.iter().filter_map(|b| match &b.kind {
        BlockKind::Heading { label: Some(l), .. } => Some(l.clone()),
        _ => None,
    });
    labels.chain(slugs(doc).into_iter().map(|(_, s)| s)).chain(html_anchors(doc).into_iter().map(|(_, n)| n)).collect()
}

/// Headings to offer for a `#` link being typed: their name (label or
/// slug) and title, in document order, those starting with `prefix` first.
pub fn anchor_suggestions(doc: &Document, prefix: &str) -> Vec<(String, String)> {
    let prefix = prefix.to_lowercase();
    let titles: std::collections::HashMap<usize, String> = doc
        .blocks
        .iter()
        .filter_map(|b| match &b.kind {
            BlockKind::Heading { content, .. } => Some((b.span.start, plain_text(content))),
            _ => None,
        })
        .collect();
    let mut found: Vec<(bool, String, String)> = heading_ids(doc)
        .into_iter()
        .filter_map(|(start, name)| {
            let title = titles.get(&start).cloned().unwrap_or_default();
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

/// An id for each top-level heading, by where it starts: its label, or else
/// its slug, so `#anchor` links reach it in HTML.
pub fn heading_ids(doc: &Document) -> Vec<(usize, String)> {
    let slugs = slugs(doc);
    let mut slugs = slugs.into_iter();
    doc.blocks
        .iter()
        .filter_map(|b| match &b.kind {
            BlockKind::Heading { label, .. } => {
                let (start, slug) = slugs.next()?;
                Some((start, label.clone().unwrap_or(slug)))
            }
            _ => None,
        })
        .filter(|(_, id)| !id.is_empty())
        .collect()
}

/// Each top-level heading's slug, made unique as GitHub does.
pub(crate) fn slugs(doc: &Document) -> Vec<(usize, String)> {
    slugs_with(doc, |_| None)
}

/// The headings' anchors, each heading's text preceded by `number` of where
/// it starts, if any (as an export writes a numbered heading).
pub(crate) fn slugs_with(doc: &Document, number: impl Fn(usize) -> Option<String>) -> Vec<(usize, String)> {
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    doc.blocks
        .iter()
        .filter_map(|b| match &b.kind {
            BlockKind::Heading { content, .. } => {
                let text = plain_text(content);
                let base = slug(&number(b.span.start).map_or(text.clone(), |n| format!("{n} {text}")));
                let n = seen.entry(base.clone()).or_insert(0);
                let slug = if *n == 0 { base } else { format!("{base}-{n}") };
                *n += 1;
                Some((b.span.start, slug))
            }
            _ => None,
        })
        .collect()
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
        // An HTML anchor: its heading, or the next one.
        let src = "<a name=\"top\"></a>\n\n# Title\n\n## <a id=\"inst\"></a>Install\n\n<a name=\"end\"></a>";
        let hd = crate::parse(src);
        assert_eq!(anchor_target(&hd, "#top"), src.find("# Title"));
        assert_eq!(anchor_target(&hd, "#inst"), src.find("## "));
        assert_eq!(anchor_target(&hd, "#end"), None);
        assert!(anchors(&hd).contains("top") && !anchors(&hd).contains("end"));
        let ids: Vec<String> = heading_ids(&doc).into_iter().map(|(_, id)| id).collect();
        assert_eq!(ids, ["i", "next-steps-now", "next-steps-now-1", "größe--maße"]);
        let names = anchors(&doc);
        assert!(["i", "intro", "next-steps-now-1"].iter().all(|a| names.contains(*a)) && !names.contains("missing"));
        assert!(names.iter().all(|a| anchor_target(&doc, &format!("#{a}")).is_some()));
        let offer = |p: &str| anchor_suggestions(&doc, p).into_iter().map(|(n, _)| n).collect::<Vec<_>>();
        assert_eq!(offer(""), ["i", "next-steps-now", "next-steps-now-1", "größe--maße"]);
        assert_eq!(offer("in"), ["i"]);
        assert_eq!(offer("now"), ["next-steps-now", "next-steps-now-1"]);
        assert_eq!(anchor_suggestions(&doc, "ma")[0], ("größe--maße".to_owned(), "Größe & Maße".to_owned()));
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

    #[test]
    fn file_names_from_the_title_or_first_heading() {
        let name = |src: &str| file_name(&crate::parse(src));
        assert_eq!(name("---\ntitle: Q3 Report: \"Draft\"\n---\n# Intro"), Some("Q3 Report Draft".into()));
        assert_eq!(name("Text first.\n\n## The *Add-in* / Benchmark\n\n# Later"), Some("The Add-in Benchmark".into()));
        assert_eq!(name("Just text."), None);
        assert_eq!(name("# ...\n"), None);
        let long = name("# A very long heading about the performance of the add-in in Word and Excel on old laptops");
        assert_eq!(long.as_deref(), Some("A very long heading about the performance of the add-in in"));
    }
}
