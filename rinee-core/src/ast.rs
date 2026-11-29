//! The syntax tree of a rinee document.
//!
//! Every node keeps the byte range of source text it was parsed from, so the
//! editor can map between rendered text and the raw Markdown. Syntax markers
//! (`**`, `# `, `{red}`, ...) are the parts of a node's span not covered by its
//! children.

use std::ops::Range;

use crate::color::Color;

pub type Span = Range<usize>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Document {
    pub front_matter: Option<FrontMatter>,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrontMatter {
    pub span: Span,
    pub entries: Vec<(String, String)>,
}

impl FrontMatter {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }
}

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
        /// `None` but for `<h1 align="center">` and the like.
        align: Align,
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
        label: Option<String>,
    },
    Quote(Vec<Block>),
    List(List),
    /// Terms, each on a line of its own, and their `: ` definitions.
    DefList(Vec<DefItem>),
    Table(Table),
    /// `<p align="center">` or `<div align="center">` (or `right`), as
    /// READMEs center a logo and badges: what it holds, so aligned; or a
    /// plain `<p>` or `<div>` (`Align::None`), holding it as it is.
    Aligned {
        align: Align,
        blocks: Vec<Block>,
    },
    Container {
        kind: ContainerKind,
        title: Vec<Inline>,
        label: Option<String>,
        blocks: Vec<Block>,
        /// How it is written.
        fence: Fence,
    },
    FootnoteDef {
        id: String,
        blocks: Vec<Block>,
    },
    ThematicBreak,
    /// `\newpage` (or `\pagebreak`) on a line of its own.
    PageBreak,
    /// `[TOC]` on a line of its own: a table of contents, as Typora has.
    Contents,
    /// `<!-- … -->` on lines of its own: a note to the writer, left out
    /// of everything exported but Markdown.
    Comment,
    /// `[label]: url`, where `[text][label]` links go. Not shown in output.
    LinkDef {
        label: String,
        url: String,
    },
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
    None,
    Left,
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
    /// Written as an HTML `<table>`, which the pipe-table commands leave be.
    pub html: bool,
    /// An HTML table whose first row has no `<th>`: no header, though
    /// `header` holds that row.
    pub headless: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub span: Span,
    pub content: Vec<Inline>,
    pub merge: Merge,
}

impl Align {
    /// As CSS and Typst name it.
    pub fn name(self) -> &'static str {
        match self {
            Align::None | Align::Left => "left",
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

/// How a container is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fence {
    /// `::: note` … `:::`.
    Colons,
    /// A GitHub alert, `> [!NOTE]`, each line a quote's.
    Alert,
    /// HTML's `<details>`, with an optional `<summary>`, to `</details>`.
    Details,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ContainerKind {
    Note,
    Tip,
    Warning,
    Important,
    Caution,
    /// A section a reader can fold away: `<details>`.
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
    /// `:tada:`, a GitHub emoji shortcode: the emoji it names. Also the
    /// tags of a `<q>`: the quotation marks a browser draws for them.
    Emoji(String),
    /// `<a name="x"></a>` (or `id`), as READMEs mark a place for `#x`
    /// links: nothing to see; the links go to its heading.
    Anchor(String),
    /// An HTML tag that styles nothing rinee draws (`<span>`, `<small>`,
    /// `<abbr>`…), around text that shows as it is: hidden.
    Tag,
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
    /// `<u>` or `<ins>`, which Markdown has no marker for.
    Underline(Vec<Inline>),
    /// `<kbd>`: a key to press.
    Kbd(Vec<Inline>),
    /// `<!-- … -->` in running text: a note to the writer, not exported.
    Comment,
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
    /// `@label`: a cross-reference.
    Ref(String),
    /// `[^id]`
    FootnoteRef(String),
    /// `^[text]`: a footnote written where it is referenced. Its `id`, `^1`,
    /// `^2`, … in reading order, can't clash with a written one.
    Note {
        id: String,
        content: Vec<Inline>,
    },
}

impl Inline {
    pub fn children(&self) -> &[Inline] {
        match &self.kind {
            InlineKind::Emph(c)
            | InlineKind::Strong(c)
            | InlineKind::Strike(c)
            | InlineKind::Highlight(c)
            | InlineKind::Underline(c)
            | InlineKind::Kbd(c)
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
            | InlineKind::Underline(c)
            | InlineKind::Kbd(c)
            | InlineKind::Sub(c)
            | InlineKind::Sup(c)
            | InlineKind::Color { children: c, .. }
            | InlineKind::Link { children: c, .. } => c,
            _ => &mut [],
        }
    }
}

/// The plain text of some inlines, without any markup.
pub fn plain_text(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for i in inlines {
        match &i.kind {
            InlineKind::Text(t) => out.push_str(t),
            InlineKind::Escape(c) => out.push(*c),
            InlineKind::Emoji(e) => out.push_str(e),
            InlineKind::Comment | InlineKind::Anchor(_) | InlineKind::Tag => {}
            InlineKind::SoftBreak | InlineKind::HardBreak => out.push(' '),
            InlineKind::Code { code, .. } => out.push_str(code),
            InlineKind::Math { math, .. } => out.push_str(math),
            InlineKind::Image { alt, .. } => out.push_str(alt),
            InlineKind::Ref(l) => {
                out.push('@');
                out.push_str(l);
            }
            InlineKind::FootnoteRef(_) => {}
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
                BlockKind::Quote(inner)
                | BlockKind::FootnoteDef { blocks: inner, .. }
                | BlockKind::Aligned { blocks: inner, .. } => blocks(inner, out),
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
                | BlockKind::Contents
                | BlockKind::Comment
                | BlockKind::LinkDef { .. } => {}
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
