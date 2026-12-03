//! What a document means beyond its syntax: what is numbered and how,
//! what each label refers to, and how its footnotes are numbered. The
//! words a reader sees ("Figure", "Section") are not here: they depend on
//! the language the document is shown in, and are the presenter's.

use crate::ast::{Block, BlockKind, ContainerKind, DefItem, Document, Inline, InlineKind, Span, plain_text};

/// The meaning rinc reads from a document. Every collection is sorted,
/// so equal documents have equal semantics.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Semantics {
    numbered: Vec<Numbered>,
    targets: Vec<Target>,
    footnotes: Vec<Footnote>,
}

/// What kind of thing a block numbers as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A heading, numbered only when the front matter says `numbering: true`.
    Heading,
    /// An image alone in a paragraph.
    Figure,
    /// A table with a caption or a label.
    Table,
    /// Display math with a label.
    Equation,
    /// A theorem, lemma, definition or example: numbered by kind.
    Environment(ContainerKind),
}

/// A numbered block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Numbered {
    /// Where the block's span starts.
    pub at: usize,
    pub kind: Kind,
    /// Its number: a heading's counts by level from the document's biggest
    /// heading (`[1, 2]` reads 1.2), one count for anything else.
    pub number: Vec<u32>,
}

/// What a label refers to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub label: String,
    /// Where the labeled block's span starts.
    pub at: usize,
    pub refers: Refers,
}

/// How a reference to a target reads, in Rin's terms.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refers {
    /// By its kind and number.
    Number { kind: Kind, number: Vec<u32> },
    /// A heading that isn't numbered: by its title, as plain text.
    Title(String),
}

/// A footnote, as defined.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Footnote {
    pub id: String,
    /// The span of its (first) definition.
    pub definition: Span,
    /// Its number: the order its first reference is met in, reading the
    /// document from the start and each footnote where it is first
    /// referenced. `None` when nothing that is read refers to it.
    pub number: Option<u32>,
}

impl Semantics {
    /// Every numbered block, in source order.
    pub fn numbered(&self) -> &[Numbered] {
        &self.numbered
    }

    /// The numbered block whose span starts at `at`.
    pub fn number_at(&self, at: usize) -> Option<&Numbered> {
        self.numbered.binary_search_by_key(&at, |n| n.at).ok().map(|i| &self.numbered[i])
    }

    /// Every label that can be referred to, by label.
    pub fn targets(&self) -> &[Target] {
        &self.targets
    }

    /// What `label` refers to.
    pub fn target(&self, label: &str) -> Option<&Target> {
        self.targets.binary_search_by(|t| t.label.as_str().cmp(label)).ok().map(|i| &self.targets[i])
    }

    /// Every footnote defined, by id.
    pub fn footnotes(&self) -> &[Footnote] {
        &self.footnotes
    }

    /// The footnote `id`, if defined.
    pub fn footnote(&self, id: &str) -> Option<&Footnote> {
        self.footnotes.binary_search_by(|f| f.id.as_str().cmp(id)).ok().map(|i| &self.footnotes[i])
    }
}

/// Reads the semantics of `doc`.
pub(crate) fn read(doc: &Document) -> Semantics {
    let numbered = doc.front_matter.as_ref().and_then(|f| f.get("numbering")) == Some("true");
    let mut c = Counters { numbered, top: usize::from(top_heading_level(doc)), ..Counters::default() };
    c.walk(&doc.blocks);
    let mut targets = c.targets;
    targets.sort_by(|a, b| a.label.cmp(&b.label));
    let mut notes = Notes::default();
    notes.collect(&doc.blocks);
    notes.read(&doc.blocks);
    let mut footnotes: Vec<Footnote> = (notes.notes.iter())
        .map(|(&id, &(definition, _))| Footnote {
            id: id.to_owned(),
            definition: definition.clone(),
            number: notes.numbers.get(id).copied(),
        })
        .collect();
    footnotes.sort_by(|a, b| a.id.cmp(&b.id));
    Semantics { numbered: c.numbered_blocks, targets, footnotes }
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

#[derive(Default)]
struct Counters {
    numbered: bool,
    /// The level numbered as 1.
    top: usize,
    headings: Vec<u32>,
    figures: u32,
    tables: u32,
    equations: u32,
    /// The count of each kind of environment, in `ContainerKind::ALL`'s
    /// order.
    environments: [u32; ContainerKind::ALL.len()],
    numbered_blocks: Vec<Numbered>,
    targets: Vec<Target>,
}

impl Counters {
    fn walk(&mut self, blocks: &[Block]) {
        for b in blocks {
            match &b.kind {
                BlockKind::Heading { level, content, label } => {
                    let level = usize::from(*level).max(self.top) - self.top + 1;
                    self.headings.resize(level, 0);
                    self.headings[level - 1] += 1;
                    let refers = if self.numbered {
                        self.number(b, Kind::Heading, self.headings.clone())
                    } else {
                        Refers::Title(plain_text(content))
                    };
                    self.add(label, b, refers);
                }
                BlockKind::Figure { label, .. } => {
                    self.figures += 1;
                    let refers = self.number(b, Kind::Figure, vec![self.figures]);
                    self.add(label, b, refers);
                }
                // Only captioned or labeled tables are numbered.
                BlockKind::Table(t) if t.caption.is_some() || t.label.is_some() => {
                    self.tables += 1;
                    let refers = self.number(b, Kind::Table, vec![self.tables]);
                    self.add(&t.label, b, refers);
                }
                // Only labeled equations are numbered.
                BlockKind::MathBlock { label: label @ Some(_), .. } => {
                    self.equations += 1;
                    let refers = self.number(b, Kind::Equation, vec![self.equations]);
                    self.add(label, b, refers);
                }
                BlockKind::Container { kind, label, blocks, .. } => {
                    // Callouts and proofs are not numbered.
                    if !kind.is_callout() && *kind != ContainerKind::Proof {
                        let i = ContainerKind::ALL.iter().position(|k| k == kind).unwrap_or(0);
                        self.environments[i] += 1;
                        let refers = self.number(b, Kind::Environment(*kind), vec![self.environments[i]]);
                        self.add(label, b, refers);
                    }
                    self.walk(blocks);
                }
                BlockKind::Quote(blocks) => self.walk(blocks),
                BlockKind::List(l) => l.items.iter().for_each(|it| self.walk(&it.blocks)),
                BlockKind::DefList(items) => items.iter().flat_map(DefItem::parts).for_each(|bs| self.walk(bs)),
                _ => {}
            }
        }
    }

    /// Numbers `b`, and says how a reference to it reads.
    fn number(&mut self, b: &Block, kind: Kind, number: Vec<u32>) -> Refers {
        self.numbered_blocks.push(Numbered { at: b.span.start, kind, number: number.clone() });
        Refers::Number { kind, number }
    }

    /// The target `label` names, unless an earlier block gave it.
    fn add(&mut self, label: &Option<String>, b: &Block, refers: Refers) {
        if let Some(l) = label
            && !self.targets.iter().any(|t| &t.label == l)
        {
            self.targets.push(Target { label: l.clone(), at: b.span.start, refers });
        }
    }
}

/// Walks the text as it is read: a footnote where it is referenced (the
/// first time), not where it is defined.
#[derive(Default)]
struct Notes<'a> {
    /// Each footnote's first definition: its span and blocks.
    notes: std::collections::BTreeMap<&'a str, (&'a Span, &'a [Block])>,
    /// The footnotes met so far, numbered in the order met.
    numbers: std::collections::BTreeMap<&'a str, u32>,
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
                    self.notes.entry(id).or_insert((&b.span, blocks));
                }
                BlockKind::Quote(inner) | BlockKind::Container { blocks: inner, .. } => self.collect(inner),
                BlockKind::List(l) => l.items.iter().for_each(|it| self.collect(&it.blocks)),
                BlockKind::DefList(items) => items.iter().flat_map(DefItem::parts).for_each(|bs| self.collect(bs)),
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
                Part::Blocks(blocks) => blocks.next().map(Self::inside_block),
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

    /// What `b` holds that is read, in order.
    fn inside_block(b: &'a Block) -> Vec<Part<'a>> {
        match &b.kind {
            BlockKind::Paragraph(i) | BlockKind::Heading { content: i, .. } => vec![Part::Inlines(i.iter())],
            BlockKind::Figure { image, .. } => vec![Part::Inlines(std::slice::from_ref(image).iter())],
            BlockKind::Quote(inner) => vec![Part::Blocks(inner.iter())],
            BlockKind::Container { title, blocks, .. } => {
                vec![Part::Inlines(title.iter()), Part::Blocks(blocks.iter())]
            }
            BlockKind::List(l) => l.items.iter().map(|it| Part::Blocks(it.blocks.iter())).collect(),
            BlockKind::DefList(items) => {
                items.iter().flat_map(DefItem::parts).map(|bs| Part::Blocks(bs.iter())).collect()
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

    /// What `i` holds that is read: a footnote referenced the first time,
    /// numbered here.
    fn inside_inline(&mut self, i: &'a Inline) -> Vec<Part<'a>> {
        match &i.kind {
            InlineKind::FootnoteRef(id) => match self.notes.get(id.as_str()) {
                Some(&(_, note)) if !self.numbers.contains_key(id.as_str()) => {
                    let n = self.numbers.len() as u32 + 1;
                    self.numbers.insert(id, n);
                    vec![Part::Blocks(note.iter())]
                }
                _ => Vec::new(),
            },
            _ => vec![Part::Inlines(i.children().iter())],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn semantics(src: &str) -> Semantics {
        crate::analyze(src).semantics().clone()
    }

    fn refers(s: &Semantics, label: &str) -> Option<Refers> {
        s.target(label).map(|t| t.refers.clone())
    }

    fn number(kind: Kind, number: &[u32]) -> Option<Refers> {
        Some(Refers::Number { kind, number: number.to_vec() })
    }

    const DOC: &str = "---\nnumbering: true\n---\n# Intro {#sec-intro}\n\n## Sub {#sec-sub}\n\n# Next {#sec-next}\n\n\
        | a |\n|---|\n| 1 |\n\n| b |\n|---|\n| 2 |\n: T {#tbl-a}\n\n\
        ![Cap](x.png){#fig-a}\n\n$$\nx\n$$ {#eq-a}\n\n$$\ny\n$$\n\n$$\nz\n$$ {#eq-b}\n\n\
        ::: theorem {#thm-a}\nT.\n:::\n\n::: lemma {#lem-a}\nL.\n:::\n\n\
        ::: theorem {#thm-b}\n$$\nw\n$$ {#eq-c}\n:::\n\n::: note {#n}\nx\n:::\n\n::: proof {#p}\ny\n:::\n\n\
        - ![In a list](y.png){#fig-b}\n";

    #[test]
    fn labels_refer_to_numbered_blocks() {
        let s = semantics(DOC);
        assert_eq!(refers(&s, "sec-intro"), number(Kind::Heading, &[1]));
        assert_eq!(refers(&s, "sec-sub"), number(Kind::Heading, &[1, 1]));
        assert_eq!(refers(&s, "sec-next"), number(Kind::Heading, &[2]));
        // The first table has neither caption nor label: not numbered.
        assert_eq!(refers(&s, "tbl-a"), number(Kind::Table, &[1]));
        assert_eq!(refers(&s, "fig-a"), number(Kind::Figure, &[1]));
        assert_eq!(refers(&s, "fig-b"), number(Kind::Figure, &[2]));
        assert_eq!(refers(&s, "eq-a"), number(Kind::Equation, &[1]));
        assert_eq!(refers(&s, "eq-b"), number(Kind::Equation, &[2]));
        assert_eq!(refers(&s, "eq-c"), number(Kind::Equation, &[3]));
        assert_eq!(refers(&s, "thm-a"), number(Kind::Environment(ContainerKind::Theorem), &[1]));
        assert_eq!(refers(&s, "lem-a"), number(Kind::Environment(ContainerKind::Lemma), &[1]));
        assert_eq!(refers(&s, "thm-b"), number(Kind::Environment(ContainerKind::Theorem), &[2]));
        // Callouts and proofs are not numbered, so not targets.
        assert_eq!((refers(&s, "n"), refers(&s, "p"), refers(&s, "nope")), (None, None, None));
        assert!(s.targets().windows(2).all(|w| w[0].label < w[1].label));
    }

    #[test]
    fn numbered_blocks_are_in_source_order() {
        let src = "---\nnumbering: true\n---\n# A\n\n## B\n\n| a |\n|---|\n| 1 |\n: Cap\n\n$$\nx\n$$ {#e}\n\n$$\ny\n$$\n\n::: lemma\nL.\n:::\n\n![](f.png)\n";
        let s = semantics(src);
        let found: Vec<(Kind, Vec<u32>)> = s.numbered().iter().map(|n| (n.kind, n.number.clone())).collect();
        assert_eq!(
            found,
            [
                (Kind::Heading, vec![1]),
                (Kind::Heading, vec![1, 1]),
                (Kind::Table, vec![1]),
                (Kind::Equation, vec![1]),
                (Kind::Environment(ContainerKind::Lemma), vec![1]),
                (Kind::Figure, vec![1]),
            ]
        );
        let at = s.numbered()[2].at;
        assert_eq!(&src[at..at + 5], "| a |");
        assert_eq!(s.number_at(at).map(|n| n.kind), Some(Kind::Table));
    }

    #[test]
    fn headings_are_unnumbered_unless_asked_and_read_as_their_title() {
        assert!(semantics("## Hello\n").numbered().is_empty());
        assert!(semantics("---\nnumbering: True\n---\n# A\n").numbered().is_empty());
        let s = semantics("---\nnumbering: false\n---\n# The *Intro* {#i}\n");
        assert_eq!(refers(&s, "i"), Some(Refers::Title("The Intro".into())));
    }

    #[test]
    fn headings_count_from_the_biggest_used() {
        let deep = semantics("---\nnumbering: true\n---\n## Deep {#d}\n\n### Deeper {#e}");
        assert_eq!(refers(&deep, "d"), number(Kind::Heading, &[1]));
        assert_eq!(refers(&deep, "e"), number(Kind::Heading, &[1, 1]));
        // A level skipped below that still counts from zero.
        let skip = semantics("---\nnumbering: true\n---\n# Top\n\n### Deep {#d}");
        assert_eq!(refers(&skip, "d"), number(Kind::Heading, &[1, 0, 1]));
    }

    #[test]
    fn the_first_definition_of_a_label_wins() {
        let s = semantics("---\nnumbering: true\n---\n# A {#x}\n\n# B {#x}");
        assert_eq!(refers(&s, "x"), number(Kind::Heading, &[1]));
        assert_eq!(s.targets().len(), 1);
    }

    #[test]
    fn footnotes_are_numbered_as_read() {
        let src = "Later[^b] and first?[^a] Again[^b].\n\n[^a]: The *a* note.[^c]\n[^b]: B.\n[^c]: Inside.\n[^d]: Unused.\n\nMissing[^x].";
        let s = semantics(src);
        let get = |id: &str| s.footnote(id).map(|f| (f.number, &src[f.definition.clone()]));
        assert_eq!(get("b"), Some((Some(1), "[^b]: B.")));
        assert_eq!(get("a"), Some((Some(2), "[^a]: The *a* note.[^c]")));
        assert_eq!(get("c"), Some((Some(3), "[^c]: Inside.")));
        assert_eq!((get("d"), get("x")), (Some((None, "[^d]: Unused.")), None));
    }

    #[test]
    fn footnotes_chained_thousands_long_are_numbered_in_order() {
        let notes: String = (0..10_000).map(|k| format!("[^n{k}]: Note {k}[^n{}].\n", k + 1)).collect();
        let s = semantics(&format!("Start[^n0].\n\n{notes}"));
        assert_eq!(s.footnote("n0").and_then(|f| f.number), Some(1));
        assert_eq!(s.footnote("n9999").and_then(|f| f.number), Some(10_000));
    }
}
