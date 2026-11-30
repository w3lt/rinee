//! The syntax tree of a rinee document.
//!
//! Every node keeps the byte range of source text it was parsed from, so the
//! editor can map between rendered text and the Rin source. Syntax markers
//! (`**`, `# `, `{red}`, ...) are the parts of a node's span not covered by its
//! children.

use std::ops::Range;

use crate::color::Color;

pub type Span = Range<usize>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Document {
    pub front_matter: Option<FrontMatter>,
    pub blocks: Vec<Block>,
    /// Every label the document gives, in source order.
    pub labels: Vec<Label>,
    /// What parsing found wrong, in source order.
    pub diagnostics: Vec<rinc::Diagnostic>,
}

pub use rinc::ast::{Entry, FrontMatter, Label};

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub kind: BlockKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum BlockKind {
    Paragraph(Vec<Inline>),
    Heading {
        level: u8,
        content: Vec<Inline>,
        label: Option<String>,
    },
    /// A paragraph holding a single image: a numbered figure.
    Figure {
        image: Inline,
        label: Option<String>,
    },
    CodeBlock {
        lang: String,
        code: String,
        /// Source range of the code lines (without fences).
        code_span: Span,
    },
    MathBlock {
        math: String,
        /// Source range of each of the formula's lines, which `math` joins
        /// with `\n`.
        lines: Vec<Span>,
        label: Option<String>,
    },
    Quote(Vec<Block>),
    List(List),
    /// Terms, each on a line of its own, and their `: ` definitions.
    DefList(Vec<DefItem>),
    Table(Table),
    Container {
        kind: ContainerKind,
        title: Vec<Inline>,
        label: Option<String>,
        blocks: Vec<Block>,
    },
    FootnoteDef {
        id: String,
        blocks: Vec<Block>,
    },
    ThematicBreak,
    /// `\newpage` on a line of its own.
    PageBreak,
    /// `@source(id, key=value, …)`: a work the document cites, declared at
    /// its start. It shows nothing where it stands.
    Source(Source),
    /// `@references()` on a line of its own: where the cited sources are
    /// listed.
    References,
}

/// A source a citation names, and what it adds (`page="12"`).
#[derive(Clone, Debug, PartialEq)]
pub struct Cited {
    pub source: String,
    pub source_span: Span,
    /// Every `key=value` after the source.
    pub args: Vec<Arg>,
    /// Source range of the source and its arguments.
    pub span: Span,
}

/// A declared source: its id, and its fields as written.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub id: String,
    pub id_span: Span,
    /// Every `key=value` after the id.
    pub fields: Vec<Arg>,
}

/// An argument of a command: `value`, or `key=value`.
#[derive(Clone, Debug, PartialEq)]
pub struct Arg {
    pub key: Option<String>,
    pub value: Value,
    /// Source range of the whole argument, key included.
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Value {
    pub kind: ValueKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ValueKind {
    /// A name, written as a label is: a source's id, `book`.
    Name(String),
    /// `"…"`, taken as written.
    Str(String),
    /// Digits: `1984`.
    Number(u32),
    /// `[a, b]`
    List(Vec<Value>),
    /// `@name(args)`: `@person(given="Ada", family="Lovelace")`.
    Call { name: String, args: Vec<Arg> },
    /// `@format(Rin text)`: text with its markup.
    Format(Vec<Inline>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct List {
    pub ordered: bool,
    pub start: u64,
    /// Tight lists have no blank lines between items.
    pub tight: bool,
    pub items: Vec<ListItem>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ListItem {
    pub span: Span,
    /// Span of the bullet or number (and the task box, if any).
    pub marker: Span,
    pub task: Option<bool>,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DefItem {
    /// A paragraph of the term's line.
    pub term: Block,
    pub defs: Vec<Definition>,
}

impl DefItem {
    /// The term's text.
    pub fn term_inlines(&self) -> &[Inline] {
        match &self.term.kind {
            BlockKind::Paragraph(i) => i,
            BlockKind::Figure { image, .. } => std::slice::from_ref(image),
            _ => &[],
        }
    }

    /// The term, then each definition's blocks.
    pub fn parts(&self) -> impl Iterator<Item = &[Block]> {
        std::iter::once(std::slice::from_ref(&self.term)).chain(self.defs.iter().map(|d| d.blocks.as_slice()))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Definition {
    pub span: Span,
    /// The `:` and the space after it.
    pub marker: Span,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    /// `---`: the default, at the left.
    None,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub aligns: Vec<Align>,
    pub header: Vec<Cell>,
    pub rows: Vec<Vec<Cell>>,
    pub caption: Option<Vec<Inline>>,
    pub label: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub span: Span,
    pub content: Vec<Inline>,
    pub merge: Merge,
}

impl Align {
    /// As CSS names it.
    pub fn name(self) -> &'static str {
        match self {
            Align::None => "left",
            Align::Center => "center",
            Align::Right => "right",
        }
    }
}

/// Merged cells: a cell holding only `<` joins the cell on its left, a cell
/// holding only `^` joins the cell above.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Merge {
    None,
    Left,
    Up,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ContainerKind {
    Note,
    Tip,
    Warning,
    Important,
    Caution,
    /// A section a reader can fold away: `::: details`.
    Details,
    Theorem,
    Lemma,
    Definition,
    Proof,
    Example,
}

impl ContainerKind {
    pub const ALL: [ContainerKind; 11] = [
        Self::Note,
        Self::Tip,
        Self::Warning,
        Self::Important,
        Self::Caution,
        Self::Details,
        Self::Theorem,
        Self::Lemma,
        Self::Definition,
        Self::Proof,
        Self::Example,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Note => "note",
            Self::Tip => "tip",
            Self::Warning => "warning",
            Self::Important => "important",
            Self::Caution => "caution",
            Self::Details => "details",
            Self::Theorem => "theorem",
            Self::Lemma => "lemma",
            Self::Definition => "definition",
            Self::Proof => "proof",
            Self::Example => "example",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name().eq_ignore_ascii_case(name))
    }

    /// Title shown when the container has none of its own.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Note => "Note",
            Self::Tip => "Tip",
            Self::Warning => "Warning",
            Self::Important => "Important",
            Self::Caution => "Caution",
            Self::Details => "Details",
            Self::Theorem => "Theorem",
            Self::Lemma => "Lemma",
            Self::Definition => "Definition",
            Self::Proof => "Proof",
            Self::Example => "Example",
        }
    }

    /// Callouts are boxes; the rest are numbered math environments
    /// (except proofs, which are unnumbered).
    pub fn is_callout(self) -> bool {
        matches!(self, Self::Note | Self::Tip | Self::Warning | Self::Important | Self::Caution | Self::Details)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Inline {
    pub kind: InlineKind,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum InlineKind {
    Text(String),
    /// A backslash escape; the span covers the backslash too.
    Escape(char),
    SoftBreak,
    HardBreak,
    Code {
        code: String,
        content: Span,
    },
    Math {
        math: String,
        content: Span,
    },
    Emph(Vec<Inline>),
    Strong(Vec<Inline>),
    Strike(Vec<Inline>),
    Highlight(Vec<Inline>),
    /// `~sub~`
    Sub(Vec<Inline>),
    /// `^sup^`
    Sup(Vec<Inline>),
    Color {
        color: Color,
        background: bool,
        children: Vec<Inline>,
    },
    Link {
        url: String,
        /// Its tooltip: `[text](url "title")`.
        title: Option<String>,
        children: Vec<Inline>,
    },
    Image {
        url: String,
        alt: String,
        /// Its tooltip: `![alt](url "title")`.
        title: Option<String>,
        attrs: Vec<(String, String)>,
        id: Option<String>,
    },
    /// `@ref(label)`: a cross-reference.
    Ref(String),
    /// `@cite(a)`, `@cite(a; b)`, `@cite(a, page="12"; b)`: the sources
    /// cited, in the order written.
    Cite(Vec<Cited>),
    /// `[^id]`
    FootnoteRef(String),
}

impl Inline {
    pub fn children(&self) -> &[Inline] {
        match &self.kind {
            InlineKind::Emph(c)
            | InlineKind::Strong(c)
            | InlineKind::Strike(c)
            | InlineKind::Highlight(c)
            | InlineKind::Sub(c)
            | InlineKind::Sup(c)
            | InlineKind::Color { children: c, .. }
            | InlineKind::Link { children: c, .. } => c,
            _ => &[],
        }
    }

    /// As `children`, to change.
    pub fn children_mut(&mut self) -> &mut [Inline] {
        match &mut self.kind {
            InlineKind::Emph(c)
            | InlineKind::Strong(c)
            | InlineKind::Strike(c)
            | InlineKind::Highlight(c)
            | InlineKind::Sub(c)
            | InlineKind::Sup(c)
            | InlineKind::Color { children: c, .. }
            | InlineKind::Link { children: c, .. } => c,
            _ => &mut [],
        }
    }
}

/// Calls `f` on every block, holders before what they hold.
pub fn each_block<'a>(blocks: &'a [Block], f: &mut impl FnMut(&'a Block)) {
    for b in blocks {
        f(b);
        match &b.kind {
            BlockKind::Quote(inner)
            | BlockKind::Container { blocks: inner, .. }
            | BlockKind::FootnoteDef { blocks: inner, .. } => each_block(inner, f),
            BlockKind::List(l) => l.items.iter().for_each(|it| each_block(&it.blocks, f)),
            BlockKind::DefList(items) => items.iter().flat_map(DefItem::parts).for_each(|bs| each_block(bs, f)),
            _ => {}
        }
    }
}

/// Calls `f` on every inline of every block, styles before what they hold.
pub fn each_inline<'a>(blocks: &'a [Block], f: &mut impl FnMut(&'a Inline)) {
    fn each<'a>(inlines: &'a [Inline], f: &mut impl FnMut(&'a Inline)) {
        for i in inlines {
            f(i);
            each(i.children(), f);
        }
    }
    each_block(blocks, &mut |b| match &b.kind {
        BlockKind::Paragraph(i) | BlockKind::Heading { content: i, .. } | BlockKind::Container { title: i, .. } => {
            each(i, f)
        }
        BlockKind::Figure { image, .. } => each(std::slice::from_ref(image), f),
        BlockKind::Table(t) => {
            std::iter::once(&t.header).chain(&t.rows).flatten().for_each(|c| each(&c.content, f));
            if let Some(c) = &t.caption {
                each(c, f);
            }
        }
        _ => {}
    });
}

/// The plain text of some inlines, without any markup.
pub fn plain_text(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for i in inlines {
        match &i.kind {
            InlineKind::Text(t) => out.push_str(t),
            InlineKind::Escape(c) => out.push(*c),
            InlineKind::SoftBreak | InlineKind::HardBreak => out.push(' '),
            InlineKind::Code { code, .. } => out.push_str(code),
            InlineKind::Math { math, .. } => out.push_str(math),
            InlineKind::Image { alt, .. } => out.push_str(alt),
            InlineKind::Ref(l) => {
                out.push('@');
                out.push_str(l);
            }
            InlineKind::FootnoteRef(_) | InlineKind::Cite(_) => {}
            _ => out.push_str(&plain_text(i.children())),
        }
    }
    out
}

/// The text a reader sees, one block a line: no markup, front matter or
/// formulas set apart. Words and characters are counted in it.
pub fn readable_text(doc: &Document) -> String {
    readable_blocks(&doc.blocks)
}

/// The text a reader sees in `bs`, as `readable_text`.
pub fn readable_blocks(bs: &[Block]) -> String {
    fn blocks(bs: &[Block], out: &mut Vec<String>) {
        for b in bs {
            match &b.kind {
                BlockKind::Paragraph(i) | BlockKind::Heading { content: i, .. } => out.push(plain_text(i)),
                BlockKind::Figure { image, .. } => out.push(plain_text(std::slice::from_ref(image))),
                BlockKind::CodeBlock { code, .. } => out.push(code.trim_end().to_owned()),
                BlockKind::Quote(inner) | BlockKind::FootnoteDef { blocks: inner, .. } => blocks(inner, out),
                BlockKind::List(l) => l.items.iter().for_each(|it| blocks(&it.blocks, out)),
                BlockKind::DefList(items) => items.iter().flat_map(DefItem::parts).for_each(|bs| blocks(bs, out)),
                BlockKind::Table(t) => {
                    for row in std::iter::once(&t.header).chain(&t.rows) {
                        let cells = row.iter().filter(|c| c.merge == Merge::None).map(|c| plain_text(&c.content));
                        out.push(cells.collect::<Vec<_>>().join(" "));
                    }
                    out.extend(t.caption.as_deref().map(plain_text));
                }
                BlockKind::Container { title, blocks: inner, .. } => {
                    out.push(plain_text(title));
                    blocks(inner, out);
                }
                BlockKind::MathBlock { .. }
                | BlockKind::ThematicBreak
                | BlockKind::PageBreak
                | BlockKind::Source(_)
                | BlockKind::References => {}
            }
        }
    }
    let mut out = Vec::new();
    blocks(bs, &mut out);
    out.retain(|l| !l.trim().is_empty());
    out.join("\n")
}

/// Words as a word processor counts them: runs between spaces that hold a
/// letter or digit (a lone `—` is none), and each Chinese or Japanese
/// character on its own, those scripts having no spaces.
pub fn word_count(text: &str) -> usize {
    fn own_word(c: char) -> bool {
        matches!(c as u32,
            0x3040..=0x30FF       // Hiragana, Katakana
            | 0x3400..=0x4DBF     // CJK Extension A
            | 0x4E00..=0x9FFF     // CJK Unified Ideographs
            | 0xF900..=0xFAFF     // CJK Compatibility Ideographs
            | 0x20000..=0x3FFFF) // CJK Extensions B and on
    }
    let mut words = 0;
    for token in text.split_whitespace() {
        let mut in_word = false;
        for c in token.chars() {
            if own_word(c) {
                words += 1;
                in_word = false;
            } else if c.is_alphanumeric() {
                if !in_word {
                    words += 1;
                    in_word = true;
                }
            } else if in_word && !matches!(c, '\'' | '’' | '-' | '.' | ',' | '_' | '@' | '/' | ':') {
                // Punctuation inside a word (it's, e-mail, 1.5) keeps it one.
                in_word = false;
            }
        }
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_counted_as_a_word_processor_does() {
        assert_eq!(word_count("It's a well-known fact — 1.5 times, e.g. so."), 8);
        assert_eq!(word_count("  "), 0);
        assert_eq!(word_count("Tiếng Việt có dấu"), 4);
        // Each Chinese or Japanese character is a word; Korean has spaces.
        assert_eq!(word_count("我爱你。"), 3);
        assert_eq!(word_count("日本語のテキスト"), 8);
        assert_eq!(word_count("Rust语言"), 3);
        assert_eq!(word_count("한국어 문장"), 2);
    }

    #[test]
    fn readable_text_leaves_the_markup_out() {
        let src = "---\ntitle: T\n---\n# Cover\n\n\\newpage\n\n- **Bold** [link](x.md) and `code`\n- [x] done\n\n> quoted\n\n| a | b |\n|---|---|\n| 1 | < |\n: Speeds\n\n::: tip Hint\nSay $x$.[^n]\n:::\n\n[^n]: A note.\n\n$$\nx^2\n$$\n\n```\nfn f()\n```\n";
        assert_eq!(
            readable_text(&crate::parse(src)),
            "Cover\nBold link and code\ndone\nquoted\na b\n1\nSpeeds\nHint\nSay x.\nA note.\nfn f()"
        );
    }
}
