//! What a document means beyond its syntax: what is numbered and how,
//! what each label refers to, how its footnotes are numbered, which source
//! each citation names and the order the citation style lists them in,
//! and the anchors `#links` reach. The
//! words a reader sees ("Figure", "Section") are not here: they depend on
//! the language the document is shown in, and are the presenter's.

use crate::ast::{
    Block, BlockKind, Chart, Cited, ContainerKind, DefItem, Document, Figure, Inline, InlineKind, Span, each_block,
    each_inline, plain_text,
};
use crate::front_matter::Settings;
use crate::sources::{CitationStyle, Locator};

/// The meaning rinc reads from a document. Every collection is sorted,
/// so equal documents have equal semantics.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Semantics {
    pub(crate) numbered: Vec<Numbered>,
    pub(crate) targets: Vec<Target>,
    pub(crate) footnotes: Vec<Footnote>,
    pub(crate) settings: Settings,
    pub(crate) citations: Vec<Citation>,
    pub(crate) listed: Vec<Listed>,
    pub(crate) anchors: Vec<Anchor>,
}

/// A citation: `@cite(a, page="12"; b)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Citation {
    /// Where the citation's span starts.
    pub at: usize,
    /// The sources it names, in the order written.
    pub cited: Vec<Cite>,
}

/// A source as a citation names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cite {
    pub id: String,
    /// The source declared with that id; `None` when none is.
    pub resolved: Option<Resolved>,
    /// Where in the source it points.
    pub locator: Option<Locator>,
}

/// A declared source a citation names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Resolved {
    /// Where the (first) `@source` with its id starts.
    pub declaration: usize,
    /// Its place in [`Semantics::listed`].
    pub position: u32,
}

/// A source the list of sources holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub id: String,
    /// Where its `@source` starts.
    pub declaration: usize,
}

/// A top-level heading, as a `#anchor` link names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Anchor {
    /// Where the heading's span starts.
    pub at: usize,
    /// Its label, if it has one.
    pub label: Option<String>,
    /// Its title as GitHub makes it an anchor, made unique as GitHub does:
    /// a repeat takes `-1`, `-2`, …
    pub slug: String,
}

impl Anchor {
    /// Its id where `#anchor` links reach it: the label, or else the slug;
    /// `None` when that is empty.
    pub fn id(&self) -> Option<&str> {
        Some(self.label.as_deref().unwrap_or(&self.slug)).filter(|id| !id.is_empty())
    }
}

/// The headings `#` links go to, by name: see [`Semantics::anchor_index`].
pub struct AnchorIndex<'a>(std::collections::HashMap<&'a str, &'a Anchor>);

impl<'a> AnchorIndex<'a> {
    /// The heading a link to `#name` goes to: the first labeled `name`,
    /// or else the first whose slug it is.
    pub fn get(&self, name: &str) -> Option<&'a Anchor> {
        self.0.get(name).copied()
    }
}

/// What kind of thing a block numbers as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A heading, numbered only when the front matter says `numbering: true`.
    Heading,
    /// An image, `@img(…)`.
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

    /// The citation style the front matter names; IEEE by default.
    pub fn citation_style(&self) -> CitationStyle {
        self.settings.citation_style
    }

    /// What the front matter sets.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Every citation, in source order.
    pub fn citations(&self) -> &[Citation] {
        &self.citations
    }

    /// The citation whose span starts at `at`.
    pub fn citation_at(&self, at: usize) -> Option<&Citation> {
        self.citations.binary_search_by_key(&at, |c| c.at).ok().map(|i| &self.citations[i])
    }

    /// The cited sources, in the order the citation style lists them: for
    /// IEEE, as first cited, reading each footnote where it is first
    /// referenced. Only cited sources are listed.
    pub fn listed(&self) -> &[Listed] {
        &self.listed
    }

    /// The top-level headings, in source order.
    pub fn anchors(&self) -> &[Anchor] {
        &self.anchors
    }

    /// The top-level headings by each name a `#` link can use, made once
    /// to look up many links.
    pub fn anchor_index(&self) -> AnchorIndex<'_> {
        let labels = self.anchors.iter().filter_map(|a| Some((a.label.as_deref()?, a)));
        let slugs = self.anchors.iter().map(|a| (a.slug.as_str(), a));
        let mut index = std::collections::HashMap::new();
        for (name, a) in labels.chain(slugs) {
            index.entry(name).or_insert(a);
        }
        AnchorIndex(index)
    }

    /// The footnote `id`, if defined.
    pub fn footnote(&self, id: &str) -> Option<&Footnote> {
        self.footnotes.binary_search_by(|f| f.id.as_str().cmp(id)).ok().map(|i| &self.footnotes[i])
    }
}

/// Reads the semantics of `doc`.
pub(crate) fn read(doc: &Document) -> Semantics {
    let settings = crate::front_matter::settings(doc);
    let mut c =
        Counters { numbered: settings.numbering, top: usize::from(top_heading_level(doc)), ..Counters::default() };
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
    let (citations, listed) = cite(doc, settings.citation_style, &notes.cited);
    let anchors = anchors(doc);
    Semantics { numbered: c.numbered_blocks, targets, footnotes, settings, citations, listed, anchors }
}

/// The document's top-level headings as anchors, each slug unique as
/// GitHub makes them: a repeat is suffixed `-1`, `-2`, …, past every slug
/// already taken, its own or another heading's.
fn anchors(doc: &Document) -> Vec<Anchor> {
    // For each slug taken, how many repeats of it were suffixed.
    let mut taken: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    doc.blocks
        .iter()
        .filter_map(|b| match &b.kind {
            BlockKind::Heading { content, label, .. } => {
                let base = slug(&plain_text(content));
                let mut slug = base.clone();
                while taken.contains_key(&slug) {
                    let n = taken.get_mut(&base).expect("the base is taken");
                    *n += 1;
                    slug = format!("{base}-{n}");
                }
                taken.insert(slug.clone(), 0);
                Some(Anchor { at: b.span.start, label: label.clone(), slug })
            }
            _ => None,
        })
        .collect()
}

/// A heading's text as GitHub makes it an anchor: lower case, spaces as
/// hyphens, punctuation dropped.
fn slug(text: &str) -> String {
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

/// Resolves the citations of `doc`, and lists the cited sources in the
/// order `style` gives them. `read` is what is cited, as [`Notes`] reads it.
fn cite(doc: &Document, style: CitationStyle, read: &[&[Cited]]) -> (Vec<Citation>, Vec<Listed>) {
    let CitationStyle::Ieee = style;
    let mut declared: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    each_block(&doc.blocks, &mut |b| {
        if let BlockKind::Source(s) = &b.kind {
            declared.entry(&s.id).or_insert(b.span.start);
        }
    });
    let mut written: Vec<(usize, &[Cited])> = Vec::new();
    each_inline(&doc.blocks, &mut |i| {
        if let InlineKind::Cite(cited) = &i.kind {
            written.push((i.span.start, cited));
        }
    });
    // Listed as first cited; then what only footnotes no text refers to cite.
    let mut listed: Vec<Listed> = Vec::new();
    let mut resolved: std::collections::BTreeMap<&str, Resolved> = std::collections::BTreeMap::new();
    for c in read.iter().copied().chain(written.iter().map(|&(_, cited)| cited)).flatten() {
        if let Some(&declaration) = declared.get(c.source.as_str()) {
            resolved.entry(&c.source).or_insert_with(|| {
                listed.push(Listed { id: c.source.clone(), declaration });
                Resolved { declaration, position: listed.len() as u32 - 1 }
            });
        }
    }
    let mut citations: Vec<Citation> = (written.into_iter())
        .map(|(at, cited)| {
            let cited = (cited.iter())
                .map(|c| Cite {
                    id: c.source.clone(),
                    resolved: resolved.get(c.source.as_str()).copied(),
                    locator: crate::sources::locator(&c.args),
                })
                .collect();
            Citation { at, cited }
        })
        .collect();
    citations.sort_by_key(|c| c.at);
    (citations, listed)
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
                // Images, charts and plots are figures, numbered together.
                BlockKind::Figure(Figure { label, .. }) | BlockKind::Chart(Chart { label, .. }) => {
                    self.figure(label, b)
                }
                BlockKind::Plot(p) => self.figure(&p.label, b),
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
                    // Callouts, proofs and blocks of no kind are not numbered.
                    if let Some(kind) = kind.filter(|k| !k.is_callout() && *k != ContainerKind::Proof) {
                        let i = ContainerKind::ALL.iter().position(|&k| k == kind).unwrap_or(0);
                        self.environments[i] += 1;
                        let refers = self.number(b, Kind::Environment(kind), vec![self.environments[i]]);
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
    /// Figure `b`, labeled `label`: numbered with the figures before it.
    fn figure(&mut self, label: &Option<String>, b: &Block) {
        self.figures += 1;
        let refers = self.number(b, Kind::Figure, vec![self.figures]);
        self.add(label, b, refers);
    }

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
    /// What each citation met so far cites, in the order met.
    cited: Vec<&'a [Cited]>,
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

    /// Reads `blocks`, numbering the footnotes met and noting what is
    /// cited. A footnote is read where it is first referenced, and may
    /// reference another: it is read a part at a time, without recursion,
    /// as footnotes may chain on and on.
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
            BlockKind::Figure(f) => vec![Part::Inlines(f.caption_inlines().iter())],
            BlockKind::Chart(c) => vec![Part::Inlines(c.caption_inlines().iter())],
            BlockKind::Plot(p) => vec![Part::Inlines(p.caption_inlines().iter())],
            BlockKind::Quote(inner) => vec![Part::Blocks(inner.iter())],
            BlockKind::Container { title, blocks, .. } => {
                let title = title.as_ref().map(|t| t.content.as_slice()).unwrap_or_default();
                vec![Part::Inlines(title.iter()), Part::Blocks(blocks.iter())]
            }
            BlockKind::List(l) => l.items.iter().map(|it| Part::Blocks(it.blocks.iter())).collect(),
            BlockKind::DefList(items) => {
                items.iter().flat_map(DefItem::parts).map(|bs| Part::Blocks(bs.iter())).collect()
            }
            BlockKind::Table(t) => {
                // Its caption is above it.
                let cells =
                    t.grid().into_iter().flat_map(crate::ast::Grid::cells).map(|c| Part::Inlines(c.content.iter()));
                std::iter::once(Part::Inlines(t.caption_inlines().iter())).chain(cells).collect()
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
    /// numbered here. What a citation cites is noted.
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
            InlineKind::Cite(cited) => {
                self.cited.push(cited);
                Vec::new()
            }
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
        @table()\n@header(a)\n@end(table)\n\n@table(caption=\"T\") {#tbl-a}\n@header(b)\n@end(table)\n\n\
        @img(\"x.png\", caption=\"Cap\") {#fig-a}\n\n@math() {#eq-a}\nx\n@end(math)\n\n@math()\ny\n@end(math)\n\n@math() {#eq-b}\nz\n@end(math)\n\n\
        @callout(theorem) {#thm-a}\nT.\n@end(callout)\n\n@callout(lemma) {#lem-a}\nL.\n@end(callout)\n\n\
        @callout(theorem) {#thm-b}\n@math() {#eq-c}\nw\n@end(math)\n@end(callout)\n\n\
        @callout(note) {#n}\nx\n@end(callout)\n\n@callout(proof) {#p}\ny\n@end(callout)\n\n\
        @callout(tip)\n@img(\"y.png\") {#fig-b}\n@end(callout)\n";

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
    fn charts_are_figures_numbered_with_images() {
        let src = "@img(\"a.png\") {#fig-a}\n\n@chart(\"s.csv\", x=\"m\") {#fig-s}\n@bar(\"v\")\n@end(chart)\n\n\
                   @img(\"b.png\") {#fig-b}\n";
        let s = semantics(src);
        assert_eq!(refers(&s, "fig-a"), number(Kind::Figure, &[1]));
        assert_eq!(refers(&s, "fig-s"), number(Kind::Figure, &[2]));
        assert_eq!(refers(&s, "fig-b"), number(Kind::Figure, &[3]));
        assert_eq!(s.number_at(src.find("@chart").unwrap()).map(|n| n.kind), Some(Kind::Figure));
    }

    #[test]
    fn a_table_caption_is_read_before_its_cells() {
        // As the caption is above it: its note is the first.
        let src = "@table(caption=@format(Cap[^c]))\n@header(a[^a])\n@end(table)\n\n[^a]: A.\n\n[^c]: C.\n";
        let a = crate::analyze(src);
        let mut found = Vec::new();
        crate::ast::each_inline(&a.document().blocks, &mut |i| {
            if let crate::ast::InlineKind::FootnoteRef(id) = &i.kind {
                found.push(id.clone());
            }
        });
        assert_eq!(found, ["c", "a"]);
        assert_eq!(["c", "a"].map(|id| a.semantics().footnote(id).and_then(|f| f.number)), [Some(1), Some(2)]);
    }

    #[test]
    fn numbered_blocks_are_in_source_order() {
        let src = "---\nnumbering: true\n---\n# A\n\n## B\n\n@table(caption=\"Cap\")\n@header(a)\n@end(table)\n\n@math() {#e}\nx\n@end(math)\n\n@math()\ny\n@end(math)\n\n@callout(lemma)\nL.\n@end(callout)\n\n@img(\"f.png\")\n";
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
        assert_eq!(&src[at..at + 6], "@table");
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

    const CITED: &str = "@source(k, type=book, title=\"K\")\n@source(l, type=book, title=\"L\")\n\
        @source(u, type=book, title=\"U\")\n@source(k, type=book, title=\"Again\")\n\n\
        See @cite(l) and @cite(k, page=\"12\"; z; l, line=\"1\", chapter=\"3\").\n\n@references()";

    #[test]
    fn citations_name_declared_sources_in_the_styles_order() {
        use crate::sources::{CitationStyle, Locator, LocatorKind};
        let s = semantics(CITED);
        assert_eq!(s.citation_style(), CitationStyle::Ieee);
        // IEEE lists the cited sources as first cited; `u` isn't cited.
        let listed: Vec<&str> = s.listed().iter().map(|l| l.id.as_str()).collect();
        assert_eq!(listed, ["l", "k"]);
        let [first, second] = s.citations() else { panic!("{:?}", s.citations()) };
        assert_eq!(&CITED[first.at..first.at + 8], "@cite(l)");
        let got: Vec<(&str, Option<u32>, Option<Locator>)> = second
            .cited
            .iter()
            .map(|c| (c.id.as_str(), c.resolved.as_ref().map(|r| r.position), c.locator.clone()))
            .collect();
        let page = Locator { kind: LocatorKind::Page, value: "12".into() };
        let chapter = Locator { kind: LocatorKind::Chapter, value: "3".into() };
        assert_eq!(got, [("k", Some(1), Some(page)), ("z", None, None), ("l", Some(0), Some(chapter))]);
        // The first declaration of an id is the one cited.
        let k = second.cited[0].resolved.as_ref().unwrap().declaration;
        assert!(CITED[k..].starts_with("@source(k, type=book, title=\"K\")"));
        assert_eq!(s.listed()[1].declaration, k);
    }

    /// The ids of the sources `text` cites, of `a` to `d`, as listed.
    fn listed(text: &str) -> Vec<String> {
        let sources: String =
            ["a", "b", "c", "d"].map(|id| format!("@source({id}, type=book, title=\"T\")\n")).concat();
        semantics(&format!("{sources}\n{text}")).listed().iter().map(|l| l.id.clone()).collect()
    }

    #[test]
    fn a_footnotes_citations_are_numbered_at_its_first_mark() {
        // Defined after the text, or before it.
        assert_eq!(listed("Text[^n] and @cite(b).\n\n[^n]: See @cite(a)."), ["a", "b"]);
        assert_eq!(listed("[^n]: See @cite(a).\n\nText @cite(b) and[^n]."), ["b", "a"]);
        // Only the first mark counts.
        assert_eq!(listed("One[^n], @cite(b), two[^n] @cite(c).\n\n[^n]: @cite(a)."), ["a", "b", "c"]);
        // A footnote in a footnote is read at its mark there.
        assert_eq!(
            listed("One[^n] @cite(d).\n\n[^m]: @cite(b).\n\n[^n]: @cite(a)[^m] @cite(c)."),
            ["a", "b", "c", "d"]
        );
    }

    #[test]
    fn a_captions_footnote_is_numbered_with_the_caption() {
        let note = "@cite(c)\n\n[^n]: @cite(a).";
        assert_eq!(listed(&format!("@img(\"x.png\", caption=@format(Cap[^n] @cite(b)))\n\n{note}")), ["a", "b", "c"]);
        let table = "@table(caption=@format(Cap[^n]))\n@header(@cite(b))\n@end(table)";
        assert_eq!(listed(&format!("{table}\n\n{note}")), ["a", "b", "c"]);
    }

    #[test]
    fn citations_no_reader_meets_are_numbered_last() {
        // A footnote without a mark, and one defined again.
        let s = "[^u]: @cite(a).\n\nText[^n] @cite(d).\n\n[^n]: @cite(c).\n\n[^n]: @cite(b).";
        assert_eq!(listed(s), ["c", "d", "a", "b"]);
    }

    #[test]
    fn headings_are_anchors_by_label_or_slug() {
        let src = "# Hello, World!\n\n## Hello, World!\n\n## Ünïcödé Title {#custom}\n\n> # Quoted\n\n# \n\n# Hello world {#hello-world-1}";
        let s = semantics(src);
        let found: Vec<(&str, Option<&str>, Option<&str>)> =
            s.anchors().iter().map(|a| (&src[a.at..a.at + 3], a.label.as_deref(), a.id())).collect();
        // Top-level headings only; repeats numbered as GitHub does.
        assert_eq!(
            found,
            [
                ("# H", None, Some("hello-world")),
                ("## ", None, Some("hello-world-1")),
                ("## ", Some("custom"), Some("custom")),
                ("# \n", None, None),
                ("# H", Some("hello-world-1"), Some("hello-world-1")),
            ]
        );
        assert_eq!(s.anchors()[2].slug, "ünïcödé-title");
        let index = s.anchor_index();
        let at = |name: &str| index.get(name).map(|a| a.at);
        // A label wins over a slug; then the first slug.
        assert_eq!(at("hello-world-1"), Some(s.anchors()[4].at));
        assert_eq!(at("hello-world"), Some(s.anchors()[0].at));
        assert_eq!(at("ünïcödé-title"), Some(s.anchors()[2].at));
        assert_eq!((at("quoted"), at("nope")), (None, None));
    }

    /// A suffixed slug that another heading already has is suffixed again,
    /// so no two headings share one, whatever their order.
    #[test]
    fn slugs_are_unique_whatever_the_order() {
        let slugs = |src: &str| semantics(src).anchors().iter().map(|a| a.slug.clone()).collect::<Vec<_>>();
        assert_eq!(slugs("# A\n\n# A\n\n# A 1\n"), ["a", "a-1", "a-1-1"]);
        assert_eq!(slugs("# A 1\n\n# A\n\n# A\n"), ["a-1", "a", "a-2"]);
    }
}
