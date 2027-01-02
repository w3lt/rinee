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

/// A data chart, its data read and checked. It is as wide as the page's
/// column, and 3/5 as high, unless `width` or `height` says otherwise
/// (one alone keeps its proportions); it is made smaller to fit the
/// column and a page.
#[derive(Clone, Debug, PartialEq)]
pub struct Chart {
    pub plot: Plot,
    pub width: Option<Length>,
    pub height: Option<Length>,
}

/// What a chart draws.
#[derive(Clone, Debug, PartialEq)]
pub enum Plot {
    /// Bars and lines over categories along x, in a slot each, on one y
    /// axis that includes 0. A legend lists the series if there are two or
    /// more.
    Cartesian { categories: Vec<String>, series: Vec<Series>, xlabel: Option<String>, ylabel: Option<String> },
    /// A slice for each category whose value is above 0, clockwise from
    /// twelve o'clock, and a legend listing every category. Values are
    /// finite and not negative, and their sum is above 0.
    Pie { categories: Vec<String>, values: Vec<f64> },
    /// Curves over a numeric x axis running exactly from `x.0` to `x.1`,
    /// and a y axis from `y.0` to `y.1`, or rounded out to ticks around it
    /// if `fit_y`; neither made to include 0. Each range is finite, from
    /// the lower end to the higher, at least 2¹² steps from one `f64` to
    /// the next apart, so that its ticks are distinct; a plot with a range
    /// that isn't is left empty. Curve n takes color n; a legend lists the
    /// curves if there are two or more. What lies outside the plot is cut
    /// off.
    Functions {
        x: (f64, f64),
        y: (f64, f64),
        fit_y: bool,
        curves: Vec<Curve>,
        xlabel: Option<String>,
        ylabel: Option<String>,
    },
    /// A dot at each point of each series, over numeric axes. Each axis
    /// runs from the least to the greatest of its values, rounded out to
    /// ticks, and is not made to include 0; values too close together to
    /// tell apart are given room around them. A point that isn't finite
    /// isn't drawn. A legend lists the series if there are two or more.
    Scatter { series: Vec<Points>, xlabel: Option<String>, ylabel: Option<String> },
}

/// A series of a scatter chart: its points, `(x, y)` in data units.
#[derive(Clone, Debug, PartialEq)]
pub struct Points {
    pub label: String,
    /// Its own color, red, green, blue and opacity, or the next of the
    /// chart's sequence.
    pub color: Option<[u8; 4]>,
    pub points: Vec<(f64, f64)>,
}

/// A curve of a function plot: its runs of points, in data units, each
/// joined by straight lines; a run of one point is a dot.
#[derive(Clone, Debug, PartialEq)]
pub struct Curve {
    pub label: String,
    pub runs: Vec<Vec<(f64, f64)>>,
}

/// A series of values, one for each category, or none where it is missing.
#[derive(Clone, Debug, PartialEq)]
pub struct Series {
    pub mark: Mark,
    pub label: String,
    /// Its own color, red, green, blue and opacity, or the next of the
    /// chart's sequence.
    pub color: Option<[u8; 4]>,
    pub values: Vec<Option<f64>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// The series' bars stand side by side with the other series' in
    /// each slot.
    Bar,
    /// A line joins the series' points, at the middle of each slot; it
    /// breaks where a value is missing, and a point alone is a dot.
    Line,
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
    /// A data chart and its caption, drawn with vectors and text.
    Chart {
        chart: Chart,
        caption: Vec<Inline>,
    },
    Code(String),
    /// A displayed formula and its number ("(1)").
    Math {
        formula: Formula,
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
    /// A callout or theorem: its heading ("Theorem 1 — Title") and content,
    /// beside a bar in a color, red, green and blue; and on a background
    /// in one, if it has one.
    Callout {
        heading: Vec<Inline>,
        blocks: Vec<Block>,
        bar: [u8; 3],
        background: Option<[u8; 3]>,
    },
    Rule,
    PageBreak,
    /// A place `Inline::Ref` links go to, named: where the next block starts.
    Anchor(String),
}

/// A formula: typeset, or set as written when it can't be.
#[derive(Clone, Debug, PartialEq)]
pub enum Formula {
    Set(Math),
    Written(String),
}

/// A formula's structure, which rinpdf typesets in STIX Two Math.
#[derive(Clone, Debug, PartialEq)]
pub enum Math {
    /// Characters drawn as one: a letter, a number, an operator, a
    /// function's name.
    Atom { text: String, class: Class, variant: Variant },
    /// Side by side, spaced as their classes say.
    Row(Vec<Math>),
    /// One over the other, a bar between.
    Fraction { numerator: Box<Math>, denominator: Box<Math> },
    /// A base and its subscript, superscript or both, set smaller.
    Scripts { base: Box<Math>, sub: Option<Box<Math>>, sup: Option<Box<Math>> },
    /// Between brackets as tall as it is: `(`, `[`, `{`, `|`, `‖`, `⌊`,
    /// `⌋`, `⌈`, `⌉` and their closing pairs, or none.
    Fenced { open: Option<char>, close: Option<char>, body: Box<Math> },
    /// A root: square, or of `index`.
    Radical { index: Option<Box<Math>>, body: Box<Math> },
    /// A large operator, a symbol such as ∑ (bigger in display style) or a
    /// name such as lim, and its limits: below and above it in display
    /// style, beside it otherwise, and always `beside` it if so (∫).
    Large { text: String, sub: Option<Box<Math>>, sup: Option<Box<Math>>, beside: bool },
    /// Space, in eighteenths of an em; none if too wide to measure.
    Space(f32),
    /// Words, upright in the text's font.
    Text(String),
    /// A base and the combining character over it: a hat, a bar, a tilde,
    /// a dot or two, an arrow.
    Accent { accent: char, base: Box<Math> },
    /// One over the other, without a bar: a binomial's numbers.
    Stack { top: Box<Math>, bottom: Box<Math> },
    /// Rows of cells in columns, as a matrix's or a case's; each cell
    /// aligned in its column, left or centered.
    Table { rows: Vec<Vec<Math>>, align: Align },
    /// Lines of a displayed formula, one under another, each centered.
    Lines(Vec<Math>),
    /// Lines of a displayed formula lined up: each line's first part ends
    /// where the others' do, and its second part, which starts with a
    /// relation, starts there.
    Aligned(Vec<(Math, Math)>),
}

impl Math {
    /// `text` of `class`, upright.
    pub fn atom(text: &str, class: Class) -> Self {
        Self::Atom { text: text.to_owned(), class, variant: Variant::Upright }
    }

    /// The characters it shows, in order.
    pub fn text(&self) -> String {
        match self {
            Self::Atom { text, .. } => text.clone(),
            Self::Row(items) => items.iter().map(Self::text).collect(),
            Self::Fraction { numerator, denominator } => {
                format!("{}/{}", numerator.operand(), denominator.operand())
            }
            Self::Fenced { open, close, body } => {
                open.iter().copied().chain(body.text().chars()).chain(*close).collect()
            }
            Self::Radical { index, body } => {
                format!("{}√{}", index.as_ref().map(|i| i.operand()).unwrap_or_default(), body.operand())
            }
            Self::Space(_) => " ".into(),
            Self::Text(text) => text.clone(),
            Self::Accent { accent, base } => format!("{}{accent}", base.operand()),
            Self::Lines(lines) => lines.iter().map(Self::text).collect::<Vec<_>>().join("\n"),
            Self::Aligned(lines) => lines.iter().map(|(a, b)| a.text() + &b.text()).collect::<Vec<_>>().join("\n"),
            Self::Stack { top, bottom } => format!("{}¦{}", top.operand(), bottom.operand()),
            Self::Table { rows, .. } => {
                let row = |r: &Vec<Math>| r.iter().map(Self::text).collect::<Vec<_>>().join(", ");
                rows.iter().map(row).collect::<Vec<_>>().join("; ")
            }
            Self::Large { text, sub, sup, .. } => {
                let mut out = text.clone();
                for (mark, script) in [("_", sub), ("^", sup)] {
                    if let Some(s) = script {
                        out = format!("{out}{mark}{}", s.operand());
                    }
                }
                out
            }
            Self::Scripts { base, sub, sup } => {
                let mut out = base.operand();
                for (mark, script) in [("_", sub), ("^", sup)] {
                    if let Some(s) = script {
                        out = format!("{out}{mark}{}", s.operand());
                    }
                }
                out
            }
        }
    }

    /// Its text as an operand: bracketed if it has parts.
    fn operand(&self) -> String {
        match self {
            Self::Atom { .. }
            | Self::Scripts { .. }
            | Self::Fenced { .. }
            | Self::Large { .. }
            | Self::Space(_)
            | Self::Text(_)
            | Self::Accent { .. } => self.text(),
            _ => format!("({})", self.text()),
        }
    }
}

/// How an atom is spaced from its neighbors, as in TeX: a binary
/// operator with no operand on one side is spaced as an ordinary atom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// A letter, a number, a symbol.
    Ordinary,
    /// A function's name or a large operator: sin, ∑.
    Operator,
    /// Joins two operands: +, ×.
    Binary,
    /// =, <, →.
    Relation,
    Opening,
    Closing,
    /// A comma.
    Punctuation,
}

/// The alphabet an atom's letters (and, but for italic, digits) are drawn
/// in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    Upright,
    /// Latin and lower-case Greek letters slanted, as variables are.
    Italic,
    Bold,
    DoubleStruck,
    Calligraphic,
    Fraktur,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table {
    /// What a [`crate::Problem`] with it names it by.
    pub id: usize,
    pub aligns: Vec<Align>,
    /// How many of the rows are the header, the first: they are bold, and
    /// repeat on each page the table goes on to.
    pub headers: usize,
    /// Each as wide as `aligns`.
    pub rows: Vec<Vec<Cell>>,
    /// Set above the table, with its number ("Table 1: …"); may be empty.
    pub caption: Vec<Inline>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    /// Drawn over this many columns and rows from its own, all of them in
    /// the header or none.
    Own { content: Vec<Inline>, columns: usize, rows: usize },
    /// Covered by one before it.
    Joined,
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
    /// A formula in the text.
    Math(Formula),
    Emph(Vec<Inline>),
    Strong(Vec<Inline>),
    Strike(Vec<Inline>),
    Highlight(Vec<Inline>),
    Sub(Vec<Inline>),
    Sup(Vec<Inline>),
    /// Text in a color, its red, green, blue and opacity; or with it behind.
    Color {
        rgba: [u8; 4],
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
