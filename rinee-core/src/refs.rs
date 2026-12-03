//! Reference targets: what `@ref(label)` points to and how it reads, numbered
//! the way the PDF numbers it.

use std::collections::{BTreeMap, HashMap};

use rinc::ast::{Block, BlockKind, ContainerKind, Document, Inline, InlineKind, plain_text};

/// Something `@ref(label)` can refer to.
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
    /// Each footnote's number, counted in reading order as the PDF counts
    /// them (0 for one nothing the PDF shows refers to), and its text.
    pub footnotes: HashMap<String, (usize, String)>,
}

/// All reference targets by label. Headings are numbered only when the
/// front matter says `numbering: true`.
pub fn targets(doc: &Document) -> HashMap<String, Target> {
    numbering(doc).targets
}

/// Numbers the document like the PDF does.
pub fn numbering(doc: &Document) -> Numbering {
    let numbered = crate::front_matter::numbering(doc);
    let top = usize::from(top_heading_level(doc));
    let mut c = Counters { numbered, top, words: crate::locale::of(doc), ..Counters::default() };
    c.walk(&doc.blocks);
    // Footnotes are numbered as the PDF meets them.
    let mut notes = Notes::default();
    notes.collect(&doc.blocks);
    notes.read(&doc.blocks);
    let number = |id: &str| notes.numbers.get(id).copied().unwrap_or(0);
    let written = (notes.notes.iter()).map(|(&id, &blocks)| (id, crate::readable::of_blocks(blocks)));
    let footnotes = written.map(|(id, text)| (id.to_owned(), (number(id), text))).collect();
    c.out.footnotes = footnotes;
    c.out
}

/// The level of the document's biggest heading: numbers count from there,
/// so a document of `###` headings numbers them 1, 2, … and not 0.0.1.
fn top_heading_level(doc: &Document) -> u8 {
    let levels = doc.blocks.iter().filter_map(|b| match b.kind {
        BlockKind::Heading { level, .. } => Some(level),
        _ => None,
    });
    levels.min().unwrap_or(1).max(1)
}

/// Walks the text as the PDF reads it: a footnote where it is referenced
/// (the first time), not where it is defined.
#[derive(Default)]
struct Notes<'a> {
    notes: HashMap<&'a str, &'a [Block]>,
    /// The footnotes met so far, numbered in the order met.
    numbers: HashMap<&'a str, usize>,
}

/// What is left to read of some blocks or inlines.
enum Part<'a> {
    Blocks(std::slice::Iter<'a, Block>),
    Inlines(std::slice::Iter<'a, Inline>),
}

impl<'a> Notes<'a> {
    fn collect(&mut self, blocks: &'a [Block]) {
        for b in blocks {
            match &b.kind {
                BlockKind::FootnoteDef { id, blocks } => {
                    self.notes.entry(id).or_insert(blocks);
                }
                BlockKind::Quote(inner) | BlockKind::Container { blocks: inner, .. } => self.collect(inner),
                BlockKind::List(l) => l.items.iter().for_each(|it| self.collect(&it.blocks)),
                BlockKind::DefList(items) => {
                    items.iter().flat_map(rinc::ast::DefItem::parts).for_each(|bs| self.collect(bs))
                }
                _ => {}
            }
        }
    }

    /// Reads `blocks`, numbering the footnotes met. A footnote is read
    /// where it is first referenced, and may reference another: it is read
    /// a part at a time, without recursion, as footnotes may chain on and
    /// on.
    fn read(&mut self, blocks: &'a [Block]) {
        let mut parts = vec![Part::Blocks(blocks.iter())];
        while let Some(part) = parts.last_mut() {
            let inside = match part {
                Part::Blocks(blocks) => blocks.next().map(|b| self.inside_block(b)),
                Part::Inlines(inlines) => inlines.next().map(|i| self.inside_inline(i)),
            };
            match inside {
                // Read next, in order.
                Some(inside) => parts.extend(inside.into_iter().rev()),
                None => {
                    parts.pop();
                }
            }
        }
    }

    /// What `b` holds that the PDF reads, in order.
    fn inside_block(&self, b: &'a Block) -> Vec<Part<'a>> {
        match &b.kind {
            BlockKind::Paragraph(i) | BlockKind::Heading { content: i, .. } => vec![Part::Inlines(i.iter())],
            BlockKind::Figure { image, .. } => vec![Part::Inlines(std::slice::from_ref(image).iter())],
            BlockKind::Quote(inner) => vec![Part::Blocks(inner.iter())],
            BlockKind::Container { title, blocks, .. } => {
                vec![Part::Inlines(title.iter()), Part::Blocks(blocks.iter())]
            }
            BlockKind::List(l) => l.items.iter().map(|it| Part::Blocks(it.blocks.iter())).collect(),
            BlockKind::DefList(items) => {
                items.iter().flat_map(rinc::ast::DefItem::parts).map(|bs| Part::Blocks(bs.iter())).collect()
            }
            BlockKind::Table(t) => {
                let cells = t.header.iter().chain(t.rows.iter().flatten()).map(|c| Part::Inlines(c.content.iter()));
                cells.chain([Part::Inlines(t.caption.as_deref().unwrap_or_default().iter())]).collect()
            }
            BlockKind::FootnoteDef { .. }
            | BlockKind::CodeBlock { .. }
            | BlockKind::MathBlock { .. }
            | BlockKind::ThematicBreak
            | BlockKind::PageBreak
            | BlockKind::Source(_)
            | BlockKind::References => Vec::new(),
        }
    }

    /// What `i` holds that the PDF reads: a footnote referenced the first
    /// time, numbered here.
    fn inside_inline(&mut self, i: &'a Inline) -> Vec<Part<'a>> {
        match &i.kind {
            InlineKind::FootnoteRef(id) => match self.notes.get(id.as_str()) {
                Some(&note) if !self.numbers.contains_key(id.as_str()) => {
                    self.numbers.insert(id, self.numbers.len() + 1);
                    vec![Part::Blocks(note.iter())]
                }
                _ => Vec::new(),
            },
            _ => vec![Part::Inlines(i.children().iter())],
        }
    }
}

/// Labels to complete `prefix` with, and how each reads: those starting
/// with it first, then those containing it, ignoring case.
pub fn suggestions(targets: &HashMap<String, Target>, prefix: &str) -> Vec<(String, String)> {
    let prefix = prefix.to_ascii_lowercase();
    let mut found: Vec<(bool, &String, &String)> = targets
        .iter()
        .map(|(l, t)| (l, &t.text))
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
                        let text = format!("{} {n}", crate::locale::container_name(*kind));
                        self.out.blocks.insert(b.span.start, text.clone());
                        self.add(label, text, false);
                    }
                    self.walk(blocks);
                }
                BlockKind::Quote(blocks) => self.walk(blocks),
                BlockKind::List(l) => {
                    for item in &l.items {
                        self.walk(&item.blocks);
                    }
                }
                BlockKind::DefList(items) => {
                    items.iter().flat_map(rinc::ast::DefItem::parts).for_each(|bs| self.walk(bs))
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

    #[test]
    fn footnotes_chained_thousands_long_are_numbered_in_order() {
        let notes: String = (0..10_000).map(|k| format!("[^n{k}]: Note {k}[^n{}].\n", k + 1)).collect();
        let n = numbering(rinc::analyze(format!("Start[^n0].\n\n{notes}")).document());
        assert_eq!(n.footnotes.get("n0").map(|f| f.0), Some(1));
        assert_eq!(n.footnotes.get("n9999").map(|f| f.0), Some(10_000));
    }

    #[test]
    fn footnotes_are_numbered_as_read() {
        let n = numbering(rinc::analyze(
            "Later[^b] and first?[^a] Again[^b].\n\n[^a]: The *a* note.[^c]\n[^b]: B.\n[^c]: Inside.\n[^d]: Unused.\n\nMissing[^x].",
        ).document());
        let get = |id: &str| n.footnotes.get(id).cloned();
        assert_eq!(get("b"), Some((1, "B.".to_owned())));
        assert_eq!(get("a"), Some((2, "The a note.".to_owned())));
        assert_eq!(get("c"), Some((3, "Inside.".to_owned())));
        assert_eq!((get("d"), get("x")), (Some((0, "Unused.".to_owned())), None));
    }

    fn text(src: &str, label: &str) -> Option<String> {
        targets(rinc::analyze(src).document()).get(label).map(|t| t.text.clone())
    }

    const DOC: &str = "---\nnumbering: true\n---\n# Intro {#sec-intro}\n\n## Sub {#sec-sub}\n\n# Next {#sec-next}\n\n\
        | a |\n|---|\n| 1 |\n\n| b |\n|---|\n| 2 |\n: T {#tbl-a}\n\n\
        ![Cap](x.png){#fig-a}\n\n$$\nx\n$$ {#eq-a}\n\n$$\ny\n$$\n\n$$\nz\n$$ {#eq-b}\n\n\
        ::: theorem {#thm-a}\nT.\n:::\n\n::: lemma {#lem-a}\nL.\n:::\n\n\
        ::: theorem {#thm-b}\n$$\nw\n$$ {#eq-c}\n:::\n\n::: note {#n}\nx\n:::\n\n::: proof {#p}\ny\n:::\n\n\
        - ![In a list](y.png){#fig-b}\n";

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
        let src = "---\nnumbering: true\n---\n# A\n\n## B\n\n| a |\n|---|\n| 1 |\n: Cap\n\n$$\nx\n$$ {#e}\n\n$$\ny\n$$\n\n::: lemma\nL.\n:::\n\n![](f.png)\n";
        let blocks: Vec<String> = numbering(rinc::analyze(src).document()).blocks.into_values().collect();
        assert_eq!(blocks, ["1", "1.1", "Table 1", "(1)", "Lemma 1", "Figure 1"]);
        let plain = numbering(rinc::analyze("---\nnumbering: no\n---\n# A\n").document());
        assert!(plain.blocks.is_empty());
    }

    #[test]
    fn callouts_and_proofs_are_not_targets() {
        assert_eq!(text(DOC, "n"), None);
        assert_eq!(text(DOC, "p"), None);
        assert_eq!(text(DOC, "nope"), None);
    }

    #[test]
    fn headings_are_unnumbered_unless_asked() {
        assert!(numbering(rinc::analyze("## Hello\n").document()).blocks.is_empty());
        assert_eq!(text("# The *Intro* {#i}\n", "i").as_deref(), Some("The Intro"));
    }

    #[test]
    fn unnumbered_headings_read_as_their_title() {
        let t = targets(rinc::analyze("---\nnumbering: false\n---\n# The *Intro* {#i}\n").document());
        assert_eq!(t["i"], Target { text: "The Intro".into(), heading: true });
    }

    #[test]
    fn headings_count_from_the_biggest_used() {
        // A document of smaller headings starts at 1, not 0.1.
        let deep = "---\nnumbering: true\n---\n## Deep {#d}\n\n### Deeper {#e}";
        assert_eq!(text(deep, "d").as_deref(), Some("Section 1"));
        assert_eq!(text(deep, "e").as_deref(), Some("Section 1.1"));
        // A level skipped below that still counts from zero.
        assert_eq!(text("---\nnumbering: true\n---\n# Top\n\n### Deep {#d}", "d").as_deref(), Some("Section 1.0.1"));
    }

    #[test]
    fn suggests_labels_starting_with_then_containing() {
        let t = targets(rinc::analyze(DOC).document());
        let s = suggestions(&t, "THM");
        assert_eq!(s, [("thm-a".into(), "Theorem 1".into()), ("thm-b".into(), "Theorem 2".into())]);
        let a: Vec<String> = suggestions(&t, "-a").into_iter().map(|(l, _)| l).collect();
        assert_eq!(a, ["eq-a", "fig-a", "lem-a", "tbl-a", "thm-a"]);
        assert_eq!(suggestions(&t, "").len(), t.len());
    }

    #[test]
    fn names_follow_the_documents_language() {
        let de = DOC.replacen("---\n", "---\nlang: de\n", 1);
        assert_eq!(text(&de, "sec-sub").as_deref(), Some("Abschnitt 1.1"));
        assert_eq!(text(&de, "tbl-a").as_deref(), Some("Tabelle 1"));
        assert_eq!(text(&de, "fig-a").as_deref(), Some("Abbildung 1"));
        assert_eq!(text(&de, "eq-b").as_deref(), Some("Gleichung 2"));
        // Environments are named in English in the PDF too.
        assert_eq!(text(&de, "thm-a").as_deref(), Some("Theorem 1"));
        let numbering = numbering(rinc::analyze(de.as_str()).document());
        assert!(numbering.blocks.values().any(|n| n == "Tabelle 1"));
    }

    #[test]
    fn the_first_definition_of_a_label_wins() {
        assert_eq!(text("---\nnumbering: true\n---\n# A {#x}\n\n# B {#x}", "x").as_deref(), Some("Section 1"));
    }
}
