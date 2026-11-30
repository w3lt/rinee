//! The document rinpdf sets: blocks of styled text, numbered and resolved
//! by whatever read the source (rinee-core, for Rin).

use std::sync::Arc;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Document {
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub author: Option<String>,
    pub date: Option<String>,
    /// Under the title: its heading ("Abstract", in the document's
    /// language) and text.
    pub abstract_: Option<(String, Vec<Inline>)>,
    /// The language the text is in, such as `en` or `pt-BR`.
    pub lang: Option<String>,
    /// A table of contents after the title, under this heading
    /// ("Contents", in the document's language).
    pub toc: Option<String>,
    pub paper: Paper,
    /// The size of the text, in points (11 if none); headings, code and
    /// notes are set in proportion.
    pub font_size: Option<f32>,
    /// The text's own font, instead of STIX Two Text. Code stays in Noto
    /// Sans Mono, and Noto Serif CJK sets the Chinese, Japanese and Korean
    /// it lacks.
    pub font: Option<Family>,
    pub blocks: Vec<Block>,
    /// The footnotes, set after the text: `Inline::Note(n)` is the n-th,
    /// counting from 1.
    pub notes: Vec<Vec<Block>>,
}

/// A font family's faces, as files the caller found. A face the document
/// needs but the family lacks makes the PDF fail: none is made up from
/// another.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Family {
    /// The family's name, for messages.
    pub name: String,
    pub regular: Option<FaceFile>,
    pub bold: Option<FaceFile>,
    pub italic: Option<FaceFile>,
    pub bold_italic: Option<FaceFile>,
}

/// A TrueType or OpenType file, or collection, and which of its faces.
#[derive(Clone, PartialEq)]
pub struct FaceFile {
    pub data: Arc<Vec<u8>>,
    /// 0 but in a collection (.ttc, .otc).
    pub index: u32,
}

impl std::fmt::Debug for FaceFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "FaceFile({} bytes, face {})", self.data.len(), self.index)
    }
}

/// A length on the page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Length {
    Points(f32),
    /// A percentage of the column's width.
    Percent(f32),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Paper {
    #[default]
    A4,
    /// US Letter.
    Letter,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Paragraph(Vec<Inline>),
    /// Level 1 to 6; a heading's number is part of its text.
    Heading {
        level: u8,
        content: Vec<Inline>,
    },
    /// An image and its caption. `image` is the file `path` names, a JPEG
    /// or PNG; a figure whose image is missing or unreadable shows its path.
    /// Its size is its pixels' at 96 an inch, unless `width` or `height`
    /// says otherwise (one alone keeps its proportions); it is made smaller
    /// to fit the column and a page.
    Figure {
        path: String,
        image: Option<Vec<u8>>,
        width: Option<Length>,
        height: Option<Length>,
        caption: Vec<Inline>,
    },
    Code(String),
    /// A displayed formula, set as written, and its number ("(1)").
    Math {
        source: String,
        number: Option<String>,
    },
    Quote(Vec<Block>),
    /// Items and their markers ("•", "1.", "[x]"). A tight list has no
    /// space after its items' paragraphs.
    List {
        tight: bool,
        items: Vec<(String, Vec<Block>)>,
    },
    /// Terms and their definitions.
    Definitions(Vec<(Vec<Inline>, Vec<Vec<Block>>)>),
    Table(Table),
    /// A callout or theorem: its heading ("Theorem 1 — Title") and content.
    Callout {
        heading: Vec<Inline>,
        blocks: Vec<Block>,
    },
    Rule,
    PageBreak,
    /// A place `Inline::Ref` links go to, named: where the next block starts.
    Anchor(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table {
    pub aligns: Vec<Align>,
    /// Cells, by row then column; a merged cell is empty.
    pub header: Vec<Vec<Inline>>,
    pub rows: Vec<Vec<Vec<Inline>>>,
    /// Set under the table, with its number ("Table 1: …").
    pub caption: Option<Vec<Inline>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Inline {
    Text(String),
    /// A line break.
    Break,
    Code(String),
    /// A formula in the text, set as written.
    Math(String),
    Emph(Vec<Inline>),
    Strong(Vec<Inline>),
    Strike(Vec<Inline>),
    Highlight(Vec<Inline>),
    Sub(Vec<Inline>),
    Sup(Vec<Inline>),
    /// Text in a color, red, green and blue; or with it behind.
    Color {
        rgb: [u8; 3],
        background: bool,
        children: Vec<Inline>,
    },
    Link {
        url: String,
        children: Vec<Inline>,
    },
    /// A link to the `Block::Anchor` named `target`.
    Ref {
        target: String,
        children: Vec<Inline>,
    },
    /// The number of a footnote, raised; it links to the footnote.
    Note(usize),
}
