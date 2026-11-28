//! Reference targets: what `@label` points to and how it reads, numbered
//! the way the PDF numbers it.

use std::collections::{BTreeMap, HashMap};

use crate::ast::{Block, BlockKind, ContainerKind, Document, Inline, InlineKind, plain_text};

/// Something `@label` can refer to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    /// How a reference to it reads, e.g. "Table 2" or "Section 1.3".
    pub text: String,
    /// For a heading in a document without heading numbers, `text` is its
    /// title (such references link to the heading instead of numbering it).
    pub heading: bool,
}

/// The numbers of a document's numbered blocks and its reference targets.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Numbering {
    /// Reference targets by label.
    pub targets: HashMap<String, Target>,
    /// How each numbered block is labeled where it stands, by the offset its
    /// span starts at: "1.2" for a heading, "Table 1", "Figure 3", "(2)" for
    /// an equation, "Theorem 1".
    pub blocks: BTreeMap<usize, String>,
    /// Whether the front matter names a bibliography, so that an `@key`
    /// matching no label cites one of its entries.
    pub cites: bool,
    /// Each footnote's number, counted in reading order as the PDF counts
    /// them (0 for one nothing the PDF shows refers to), and its text.
    pub footnotes: HashMap<String, (usize, String)>,
}

/// All reference targets by label. Headings are numbered unless the front
/// matter says `numbering: false`.
pub fn targets(doc: &Document) -> HashMap<String, Target> {
    numbering(doc).targets
}

/// Numbers the document like the PDF does.
pub fn numbering(doc: &Document) -> Numbering {
    let numbered = doc
        .front_matter
        .as_ref()
        .and_then(|f| f.get("numbering"))
        .is_none_or(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "true" | "yes" | "on" | "1" | ""));
    let top = usize::from(top_heading_level(doc));
    let mut c = Counters { numbered, top, words: crate::locale::of(doc), ..Counters::default() };
    c.walk(&doc.blocks);
    c.out.cites = doc.front_matter.as_ref().and_then(|f| f.get("bibliography")).is_some_and(|v| !v.trim().is_empty());
    // The walk that finds citations meets the footnotes as the PDF does.
    let mut cited = Cited::new(&c.out);
    cited.collect(&doc.blocks);
    cited.blocks(&doc.blocks);
    let number = |id: &str| cited.visited.iter().position(|&v| v == id).map_or(0, |i| i + 1);
    let written = (cited.notes.iter()).map(|(&id, &blocks)| (id, crate::ast::readable_blocks(blocks)));
    let inline = (cited.inline_notes.iter()).map(|(&id, &content)| (id, crate::ast::plain_text(content)));
    let footnotes = written.chain(inline).map(|(id, text)| (id.to_owned(), (number(id), text))).collect();
    c.out.footnotes = footnotes;
    c.out
}

/// The level of the document's biggest heading: numbers count from there,
/// so a document of `###` headings numbers them 1, 2, … and not 0.0.1.
pub fn top_heading_level(doc: &Document) -> u8 {
    let levels = doc.blocks.iter().filter_map(|b| match b.kind {
        BlockKind::Heading { level, .. } => Some(level),
        _ => None,
    });
    levels.min().unwrap_or(1).max(1)
}

/// The keys the document cites from its bibliography, each time it cites
/// them, in the order they stand: `@key`s that are no label. Empty without
/// a bibliography.
pub fn citation_keys(doc: &Document) -> Vec<String> {
    let numbering = numbering(doc);
    if !numbering.cites {
        return Vec::new();
    }
    let mut c = Cited::new(&numbering);
    c.collect(&doc.blocks);
    c.blocks(&doc.blocks);
    c.out
}

/// Walks the text as the PDF reads it: a footnote where it is referenced
/// (the first time), not where it is defined.
struct Cited<'a> {
    numbering: &'a Numbering,
    notes: HashMap<&'a str, &'a [Block]>,
    /// `^[…]` notes, met as the walk reaches them.
    inline_notes: HashMap<&'a str, &'a [Inline]>,
    visited: Vec<&'a str>,
    out: Vec<String>,
}

impl<'a> Cited<'a> {
    fn new(numbering: &'a Numbering) -> Self {
        Self { numbering, notes: HashMap::new(), inline_notes: HashMap::new(), visited: Vec::new(), out: Vec::new() }
    }

    fn collect(&mut self, blocks: &'a [Block]) {
        for b in blocks {
            match &b.kind {
                BlockKind::FootnoteDef { id, blocks } => {
                    self.notes.entry(id).or_insert(blocks);
                }
                BlockKind::Quote(inner)
                | BlockKind::Container { blocks: inner, .. }
                | BlockKind::Aligned { blocks: inner, .. } => self.collect(inner),
                BlockKind::List(l) => l.items.iter().for_each(|it| self.collect(&it.blocks)),
                BlockKind::DefList(items) => {
                    items.iter().flat_map(crate::ast::DefItem::parts).for_each(|bs| self.collect(bs))
                }
                _ => {}
            }
        }
    }

    fn blocks(&mut self, blocks: &'a [Block]) {
        for b in blocks {
            match &b.kind {
                BlockKind::Paragraph(i) | BlockKind::Heading { content: i, .. } => self.inlines(i),
                BlockKind::Figure { image, .. } => self.inlines(std::slice::from_ref(image)),
                BlockKind::Quote(inner) | BlockKind::Aligned { blocks: inner, .. } => self.blocks(inner),
                BlockKind::Container { title, blocks, .. } => {
                    self.inlines(title);
                    self.blocks(blocks);
                }
                BlockKind::List(l) => l.items.iter().for_each(|it| self.blocks(&it.blocks)),
                BlockKind::DefList(items) => {
                    items.iter().flat_map(crate::ast::DefItem::parts).for_each(|bs| self.blocks(bs))
                }
                BlockKind::Table(t) => {
                    for cell in t.header.iter().chain(t.rows.iter().flatten()) {
                        self.inlines(&cell.content);
                    }
                    self.inlines(t.caption.as_deref().unwrap_or_default());
                }
                BlockKind::FootnoteDef { .. }
                | BlockKind::CodeBlock { .. }
                | BlockKind::MathBlock { .. }
                | BlockKind::ThematicBreak
                | BlockKind::PageBreak
                | BlockKind::Contents
                | BlockKind::Comment
                | BlockKind::LinkDef { .. } => {}
            }
        }
    }

    fn inlines(&mut self, inlines: &'a [Inline]) {
        for i in inlines {
            match &i.kind {
                InlineKind::Ref(label) if !self.numbering.targets.contains_key(label) => self.out.push(label.clone()),
                InlineKind::FootnoteRef(id) => {
                    if let Some(&note) = self.notes.get(id.as_str())
                        && !self.visited.contains(&id.as_str())
                    {
                        self.visited.push(id);
                        self.blocks(note);
                    }
                }
                InlineKind::Note { id, content } => {
                    self.visited.push(id);
                    self.inline_notes.insert(id, content);
                    self.inlines(content);
                }
                _ => self.inlines(i.children()),
            }
        }
    }
}

/// Labels to complete `prefix` with, and how each reads: those starting
/// with it first, then those containing it, ignoring case.
/// Bibliography keys in `cites` (key, how the entry reads) are offered too,
/// unless a label has the same name.
pub fn suggestions(
    targets: &HashMap<String, Target>,
    cites: &[(String, String)],
    prefix: &str,
) -> Vec<(String, String)> {
    let prefix = prefix.to_ascii_lowercase();
    let labels = targets.iter().map(|(l, t)| (l, &t.text));
    let keys = cites.iter().filter(|(k, _)| !targets.contains_key(k)).map(|(k, d)| (k, d));
    let mut found: Vec<(bool, &String, &String)> = labels
        .chain(keys)
        .filter_map(|(label, reads)| {
            let l = label.to_ascii_lowercase();
            if l.starts_with(&prefix) {
                Some((false, label, reads))
            } else if l.contains(&prefix) {
                Some((true, label, reads))
            } else {
                None
            }
        })
        .collect();
    found.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
    found.into_iter().map(|(_, l, r)| (l.clone(), r.clone())).collect()
}

#[derive(Default)]
struct Counters {
    numbered: bool,
    /// The level numbered as 1.
    top: usize,
    words: crate::locale::Words,
    headings: Vec<u32>,
    figures: u32,
    tables: u32,
    equations: u32,
    environments: HashMap<ContainerKind, u32>,
    out: Numbering,
}

impl Counters {
    fn walk(&mut self, blocks: &[Block]) {
        for b in blocks {
            match &b.kind {
                BlockKind::Heading { level, content, label, .. } => {
                    let level = usize::from(*level).max(self.top) - self.top + 1;
                    self.headings.resize(level, 0);
                    self.headings[level - 1] += 1;
                    let text = if self.numbered {
                        let n: Vec<String> = self.headings.iter().map(u32::to_string).collect();
                        let n = n.join(".");
                        self.out.blocks.insert(b.span.start, n.clone());
                        format!("{} {n}", self.words.heading)
                    } else {
                        plain_text(content)
                    };
                    self.add(label, text, true);
                }
                BlockKind::Figure { label, .. } => {
                    self.figures += 1;
                    let text = format!("{} {}", self.words.figure, self.figures);
                    self.out.blocks.insert(b.span.start, text.clone());
                    self.add(label, text, false);
                }
                // Only captioned or labeled tables are numbered figures.
                BlockKind::Table(t) if t.caption.is_some() || t.label.is_some() => {
                    self.tables += 1;
                    let text = format!("{} {}", self.words.table, self.tables);
                    self.out.blocks.insert(b.span.start, text.clone());
                    self.add(&t.label, text, false);
                }
                // Only labeled equations are numbered.
                BlockKind::MathBlock { label: label @ Some(_), .. } => {
                    self.equations += 1;
                    self.out.blocks.insert(b.span.start, format!("({})", self.equations));
                    let text = format!("{} {}", self.words.equation, self.equations);
                    self.add(label, text, false);
                }
                BlockKind::Container { kind, label, blocks, .. } => {
                    // Callouts and proofs are not numbered.
                    if !kind.is_callout() && *kind != ContainerKind::Proof {
                        let n = self.environments.entry(*kind).or_default();
                        *n += 1;
                        let text = format!("{} {n}", kind.display_name());
                        self.out.blocks.insert(b.span.start, text.clone());
                        self.add(label, text, false);
                    }
                    self.walk(blocks);
                }
                BlockKind::Quote(blocks) | BlockKind::Aligned { blocks, .. } => self.walk(blocks),
                BlockKind::List(l) => {
                    for item in &l.items {
                        self.walk(&item.blocks);
                    }
                }
                BlockKind::DefList(items) => {
                    items.iter().flat_map(crate::ast::DefItem::parts).for_each(|bs| self.walk(bs))
                }
                _ => {}
            }
        }
    }

    fn add(&mut self, label: &Option<String>, text: String, heading: bool) {
        if let Some(l) = label {
            self.out.targets.entry(l.clone()).or_insert(Target { text, heading });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    #[test]
    fn footnotes_are_numbered_as_read() {
        let n = numbering(&crate::parse(
            "Later[^b] and first?[^a] Again[^b].\n\n[^a]: The *a* note.[^c]\n[^b]: B.\n[^c]: Inside.\n[^d]: Unused.\n\nMissing[^x].",
        ));
        let get = |id: &str| n.footnotes.get(id).cloned();
        assert_eq!(get("b"), Some((1, "B.".to_owned())));
        assert_eq!(get("a"), Some((2, "The a note.".to_owned())));
        assert_eq!(get("c"), Some((3, "Inside.".to_owned())));
        assert_eq!((get("d"), get("x")), (Some((0, "Unused.".to_owned())), None));

        // Notes written in place count in with the others, as read.
        let n = numbering(&crate::parse("One^[In *place*.] two[^a] three^[Again, see @x].\n\n[^a]: A^[Nested.]."));
        let get = |id: &str| n.footnotes.get(id).cloned();
        assert_eq!(get("^1"), Some((1, "In place.".to_owned())));
        assert_eq!(get("a"), Some((2, "A.".to_owned())));
        assert_eq!(get("^3"), Some((3, "Nested.".to_owned())));
        assert_eq!(get("^2"), Some((4, "Again, see @x".to_owned())));
    }

    fn text(src: &str, label: &str) -> Option<String> {
        targets(&parse(src)).get(label).map(|t| t.text.clone())
    }

    const DOC: &str = "# Intro {#sec-intro}\n\n## Sub {#sec-sub}\n\n# Next {#sec-next}\n\n\
        | a |\n|---|\n| 1 |\n\n| b |\n|---|\n| 2 |\n: T {#tbl-a}\n\n\
        ![Cap](x.png){#fig-a}\n\n$$ x $$ {#eq-a}\n\n$$ y $$\n\n$$ z $$ {#eq-b}\n\n\
        ::: theorem {#thm-a}\nT.\n:::\n\n::: lemma {#lem-a}\nL.\n:::\n\n\
        ::: theorem {#thm-b}\n$$ w $$ {#eq-c}\n:::\n\n::: note {#n}\nx\n:::\n\n::: proof {#p}\ny\n:::\n\n\
        - ![In a list](y.png){#fig-b}\n";

    #[test]
    fn citations_are_listed_in_order() {
        let doc = crate::parse(
            "---\nbibliography: r.bib\n---\n# A {#sec-a}\n\n**See @b** and @sec-a.\n\n\
             - @a[^n]\n\n| x |\n|---|\n| @b |\n\n[^n]: Also @c.\n\n[^u]: Unused @d.\n",
        );
        // A footnote's citations count where it is referenced, as in the PDF;
        // an unreferenced footnote cites nothing.
        assert_eq!(citation_keys(&doc), ["b", "a", "c", "b"]);
        assert!(citation_keys(&crate::parse("See @b.")).is_empty());
    }

    #[test]
    fn a_bibliography_turns_on_citations() {
        assert!(numbering(&crate::parse("---\nbibliography: refs.bib\n---\nx")).cites);
        assert!(!numbering(&crate::parse("---\nbibliography:\n---\nx")).cites);
        assert!(!numbering(&crate::parse(DOC)).cites);
    }

    #[test]
    fn numbers_like_the_pdf() {
        assert_eq!(text(DOC, "sec-intro").as_deref(), Some("Section 1"));
        assert_eq!(text(DOC, "sec-sub").as_deref(), Some("Section 1.1"));
        assert_eq!(text(DOC, "sec-next").as_deref(), Some("Section 2"));
        // The first table has neither caption nor label: not numbered.
        assert_eq!(text(DOC, "tbl-a").as_deref(), Some("Table 1"));
        assert_eq!(text(DOC, "fig-a").as_deref(), Some("Figure 1"));
        assert_eq!(text(DOC, "fig-b").as_deref(), Some("Figure 2"));
        assert_eq!(text(DOC, "eq-a").as_deref(), Some("Equation 1"));
        assert_eq!(text(DOC, "eq-b").as_deref(), Some("Equation 2"));
        assert_eq!(text(DOC, "eq-c").as_deref(), Some("Equation 3"));
        assert_eq!(text(DOC, "thm-a").as_deref(), Some("Theorem 1"));
        assert_eq!(text(DOC, "lem-a").as_deref(), Some("Lemma 1"));
        assert_eq!(text(DOC, "thm-b").as_deref(), Some("Theorem 2"));
    }

    #[test]
    fn numbers_blocks_where_they_stand() {
        let src = "# A\n\n## B\n\n| a |\n|---|\n| 1 |\n: Cap\n\n$$ x $$ {#e}\n\n$$ y $$\n\n::: lemma\nL.\n:::\n\n![](f.png)\n";
        let blocks: Vec<String> = numbering(&parse(src)).blocks.into_values().collect();
        assert_eq!(blocks, ["1", "1.1", "Table 1", "(1)", "Lemma 1", "Figure 1"]);
        let plain = numbering(&parse("---\nnumbering: no\n---\n# A\n"));
        assert!(plain.blocks.is_empty());
    }

    #[test]
    fn callouts_and_proofs_are_not_targets() {
        assert_eq!(text(DOC, "n"), None);
        assert_eq!(text(DOC, "p"), None);
        assert_eq!(text(DOC, "nope"), None);
    }

    #[test]
    fn unnumbered_headings_read_as_their_title() {
        let t = targets(&parse("---\nnumbering: false\n---\n# The *Intro* {#i}\n"));
        assert_eq!(t["i"], Target { text: "The Intro".into(), heading: true });
    }

    #[test]
    fn headings_count_from_the_biggest_used() {
        // A document of smaller headings starts at 1, not 0.1.
        assert_eq!(text("## Deep {#d}\n\n### Deeper {#e}", "d").as_deref(), Some("Section 1"));
        assert_eq!(text("## Deep {#d}\n\n### Deeper {#e}", "e").as_deref(), Some("Section 1.1"));
        // A level skipped below that still counts from zero.
        assert_eq!(text("# Top\n\n### Deep {#d}", "d").as_deref(), Some("Section 1.0.1"));
    }

    #[test]
    fn suggests_labels_starting_with_then_containing() {
        let t = targets(&parse(DOC));
        let s = suggestions(&t, &[], "THM");
        assert_eq!(s, [("thm-a".into(), "Theorem 1".into()), ("thm-b".into(), "Theorem 2".into())]);
        let a: Vec<String> = suggestions(&t, &[], "-a").into_iter().map(|(l, _)| l).collect();
        assert_eq!(a, ["eq-a", "fig-a", "lem-a", "tbl-a", "thm-a"]);
        assert_eq!(suggestions(&t, &[], "").len(), t.len());
        // Bibliography keys come too, but a label wins over a key of its name.
        let cites =
            [("thm-a", "Not this"), ("thmison:99", "Thmison 1999 · T")].map(|(k, d)| (k.to_owned(), d.to_owned()));
        let s = suggestions(&t, &cites, "thm");
        assert!(s.contains(&("thmison:99".to_owned(), "Thmison 1999 · T".to_owned())), "{s:?}");
        assert!(!s.iter().any(|(_, r)| r == "Not this"), "{s:?}");
    }

    #[test]
    fn names_follow_the_documents_language() {
        let de = format!("---\nlang: de\n---\n{DOC}");
        assert_eq!(text(&de, "sec-sub").as_deref(), Some("Abschnitt 1.1"));
        assert_eq!(text(&de, "tbl-a").as_deref(), Some("Tabelle 1"));
        assert_eq!(text(&de, "fig-a").as_deref(), Some("Abbildung 1"));
        assert_eq!(text(&de, "eq-b").as_deref(), Some("Gleichung 2"));
        // Environments are named in English in the PDF too.
        assert_eq!(text(&de, "thm-a").as_deref(), Some("Theorem 1"));
        let numbering = numbering(&parse(&de));
        assert!(numbering.blocks.values().any(|n| n == "Tabelle 1"));
    }

    #[test]
    fn the_first_definition_of_a_label_wins() {
        assert_eq!(text("# A {#x}\n\n# B {#x}", "x").as_deref(), Some("Section 1"));
    }
}
