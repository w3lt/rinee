//! The syntax tree of a Rin document.
//!
//! Every node keeps the byte range of source text it was parsed from, so an
//! editor can map between rendered text and the source. Syntax markers
//! (`**`, `# `, `{red}`, …) are the parts of a node's span not covered by its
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
}

/// A label as written: `{#name}`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Label {
    pub name: String,
    /// Source range of the `{#name}` or `#name`.
    pub span: Span,
}

/// `---`, `key: value` lines, then `---` (or `...`), opening the document.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrontMatter {
    pub span: Span,
    pub entries: Vec<Entry>,
}

/// A `key: value` line of the front matter.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub key: String,
    /// As written.
    pub value: String,
    /// Source range of the value.
    pub value_span: Span,
}

impl FrontMatter {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.entry(key).map(|e| e.value.as_str())
    }

    pub fn entry(&self, key: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.key == key)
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
    /// `# Title {#label}`, one to six `#`.
    Heading {
        level: u8,
        content: Vec<Inline>,
        label: Option<String>,
    },
    /// `@img("path", …) {#label}`: an image, as a numbered figure.
    Figure(Figure),
    /// `@chart("data.csv", …) {#label}`, its series, `@end(chart)`: a
    /// chart of a CSV file's data, as a numbered figure.
    Chart(Chart),
    /// `@plot(xmin=…, xmax=…, …) {#label}`, a function a line,
    /// `@end(plot)`: a plot of functions of x, as a numbered figure.
    /// Boxed: it is the largest block, and every block would be its size.
    Plot(Box<Plot>),
    /// `@code(lang)`, or `@code()` for plain text, its lines, `@end(code)`.
    CodeBlock {
        /// Empty for plain text.
        lang: String,
        code: String,
        /// Source range of the code lines (without `@code(…)` and
        /// `@end(code)`).
        code_span: Span,
    },
    /// `@math() {#label}`, the formula's lines, `@end(math)`.
    MathBlock {
        math: String,
        /// Source range of the formula's lines (without the `@math()` and
        /// `@end(math)` lines): `math` is the source there.
        content: Span,
        label: Option<String>,
        /// `math` parsed as display math. Its spans are offsets into
        /// `math`.
        formula: crate::math::Parsed,
    },
    Quote(Vec<Block>),
    List(List),
    /// Terms, each on a line of its own, and their `: ` definitions.
    DefList(Vec<DefItem>),
    Table(Table),
    /// `@callout(kind) {#label}`, its `@title(…)`, its blocks, then
    /// `@end(callout)`.
    Container {
        /// `None` when its kind is no kind of callout, an error.
        kind: Option<ContainerKind>,
        title: Option<Title>,
        label: Option<String>,
        blocks: Vec<Block>,
    },
    /// `[^id]: …`
    FootnoteDef {
        id: String,
        blocks: Vec<Block>,
    },
    /// `---`, `***` or `___`.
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

/// `@title(text)`, on a line of its own: the title of the block holding
/// it, as Rin text.
#[derive(Clone, Debug, PartialEq)]
pub struct Title {
    pub content: Vec<Inline>,
    /// From its `@` to its `)`.
    pub span: Span,
}

/// An image, as a numbered figure: `@img("path", caption=…, width="…",
/// height="…") {#label}`, every argument but the path optional.
#[derive(Clone, Debug, PartialEq)]
pub struct Figure {
    /// The image file's path, as its string holds it.
    pub path: String,
    /// Source range of the path's string, its quotes included; empty, after
    /// the `@img(`, when no path is given.
    pub path_span: Span,
    pub caption: Option<Caption>,
    pub width: Option<Size>,
    pub height: Option<Size>,
    pub label: Option<String>,
}

impl Figure {
    /// The caption's Rin text: none for a caption in a string.
    pub fn caption_inlines(&self) -> &[Inline] {
        self.caption.as_ref().map_or(&[], Caption::inlines)
    }
}

impl Chart {
    /// The caption's Rin text: none for a caption in a string.
    pub fn caption_inlines(&self) -> &[Inline] {
        self.caption.as_ref().map_or(&[], Caption::inlines)
    }
}

impl Plot {
    /// The caption's Rin text: none for a caption in a string.
    pub fn caption_inlines(&self) -> &[Inline] {
        self.caption.as_ref().map_or(&[], Caption::inlines)
    }
}

/// A figure's caption.
#[derive(Clone, Debug, PartialEq)]
pub enum Caption {
    /// `caption="…"`: text, as the string holds it.
    Text { text: String, span: Span },
    /// `caption=@format(…)`: Rin text, its markup kept.
    Format { inlines: Vec<Inline>, span: Span },
}

impl Caption {
    /// Source range of the caption's value.
    pub fn span(&self) -> &Span {
        match self {
            Caption::Text { span, .. } | Caption::Format { span, .. } => span,
        }
    }

    /// Its Rin text: none for a caption in a string.
    pub fn inlines(&self) -> &[Inline] {
        match self {
            Caption::Format { inlines, .. } => inlines,
            Caption::Text { .. } => &[],
        }
    }

    /// The caption's text, without markup.
    pub fn plain_text(&self) -> String {
        match self {
            Caption::Text { text, .. } => text.clone(),
            Caption::Format { inlines, .. } => plain_text(inlines),
        }
    }
}

/// A figure's `width` or `height`, as its string holds it: a number and a
/// unit, which what sets the figure reads.
#[derive(Clone, Debug, PartialEq)]
pub struct Size {
    pub value: String,
    /// Source range of the string, its quotes included.
    pub span: Span,
}

/// A chart of a CSV file's data, as a numbered figure:
/// `@chart("data.csv", x="month", …) {#label}`, a series a line, then
/// `@end(chart)`.
#[derive(Clone, Debug, PartialEq)]
pub struct Chart {
    /// The CSV file's path, as its string holds it.
    pub path: String,
    /// Source range of the path's string, its quotes included; empty, after
    /// the `@chart(`, when no path is given.
    pub path_span: Span,
    /// The column of its categories; `None` when it names none, or both
    /// kinds, an error.
    pub axis: Option<Axis>,
    pub caption: Option<Caption>,
    pub xlabel: Option<Quoted>,
    pub ylabel: Option<Quoted>,
    pub width: Option<Size>,
    pub height: Option<Size>,
    pub label: Option<String>,
    pub series: Vec<Series>,
}

/// A plot of real functions of x, as a numbered figure:
/// `@plot(xmin=-5, xmax=5, …) {#label}`, a function a line, then
/// `@end(plot)`. See [`crate::plots`].
#[derive(Clone, Debug, PartialEq)]
pub struct Plot {
    /// The range of x drawn; `None` where not given, or not a finite
    /// number.
    pub xmin: Option<Bound>,
    pub xmax: Option<Bound>,
    /// The range of y shown, when given.
    pub ymin: Option<Bound>,
    pub ymax: Option<Bound>,
    pub caption: Option<Caption>,
    pub xlabel: Option<Quoted>,
    pub ylabel: Option<Quoted>,
    pub width: Option<Size>,
    pub height: Option<Size>,
    pub label: Option<String>,
    /// Its functions, in the order they are defined.
    pub functions: Vec<PlotFunction>,
}

/// A number bounding a plot's range, as written: `-5`, `0.25`.
#[derive(Clone, Debug, PartialEq)]
pub struct Bound {
    pub value: String,
    pub span: Span,
}

/// A function of a plot: its line, `f(x) = x^2`, a formula.
#[derive(Clone, Debug, PartialEq)]
pub struct PlotFunction {
    /// The letter naming it.
    pub name: char,
    /// The line as written, without the spaces around it.
    pub math: String,
    /// Source range of `math`.
    pub span: Span,
    /// The line parsed, the names defined up to it declared functions;
    /// its spans are offsets into `math`.
    pub formula: crate::math::Parsed,
}

/// What a chart's data is along: its x axis, categories for bars and
/// lines or numbers for points; or the slices of a pie.
#[derive(Clone, Debug, PartialEq)]
pub enum Axis {
    /// `x="column"`.
    X(Quoted),
    /// `category="column"`.
    Category(Quoted),
}

impl Axis {
    /// The column it names.
    pub fn column(&self) -> &Quoted {
        match self {
            Axis::X(c) | Axis::Category(c) => c,
        }
    }
}

/// A series of a chart: `@bar("column", label="…", color="…")`, or a
/// `@line(…)`, `@scatter(…)` or `@pie(…)`, on its own line in the chart's
/// body.
#[derive(Clone, Debug, PartialEq)]
pub struct Series {
    pub kind: SeriesKind,
    /// The column of its values.
    pub column: Quoted,
    pub label: Option<Quoted>,
    /// Its color, and the source range of its string.
    pub color: Option<(Color, Span)>,
    /// Source range of the whole command.
    pub span: Span,
}

/// How a series is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SeriesKind {
    Bar,
    Line,
    /// Points, each at its row's x and its value.
    Scatter,
    Pie,
}

impl SeriesKind {
    pub const ALL: [SeriesKind; 4] = [SeriesKind::Bar, SeriesKind::Line, SeriesKind::Scatter, SeriesKind::Pie];

    /// Its command's name.
    pub fn name(self) -> &'static str {
        match self {
            SeriesKind::Bar => "bar",
            SeriesKind::Line => "line",
            SeriesKind::Scatter => "scatter",
            SeriesKind::Pie => "pie",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name() == name)
    }
}

/// A string argument, as it holds it, and where it is written.
#[derive(Clone, Debug, PartialEq)]
pub struct Quoted {
    pub value: String,
    /// Source range of the string, its quotes included.
    pub span: Span,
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
    /// A number, as written: `1984`, `-5`, `0.25`. See
    /// [`args::finite`](crate::args::finite) and
    /// [`args::whole`](crate::args::whole).
    Number(String),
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

/// How a table's column aligns: `align=[left, center, right]`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

/// `@table(caption=…, align=[…]) {#label}`, a `@header(…)` or `@row(…)` a
/// line, then `@end(table)`; or `@table("data.csv", …) {#label}` alone.
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub content: TableContent,
    /// How each column aligns; as `align` has them when only the file says
    /// how many columns there are.
    pub aligns: Vec<Align>,
    /// Where `align`'s list is written.
    pub align_span: Option<Span>,
    /// Shown above it.
    pub caption: Option<Caption>,
    pub label: Option<String>,
}

impl Table {
    /// The caption's text and marks.
    pub fn caption_inlines(&self) -> &[Inline] {
        self.caption.as_ref().map_or(&[], Caption::inlines)
    }

    /// Its rows, if they are its own.
    pub fn grid(&self) -> Option<&Grid> {
        match &self.content {
            TableContent::Rows(grid) => Some(grid),
            TableContent::File(_) => None,
        }
    }

    /// The file it draws, if it draws one.
    pub fn file(&self) -> Option<&TableFile> {
        match &self.content {
            TableContent::Rows(_) => None,
            TableContent::File(file) => Some(file),
        }
    }
}

/// Where a table's rows are.
#[derive(Clone, Debug, PartialEq)]
pub enum TableContent {
    /// In its body.
    Rows(Grid),
    /// In a data file, the first the header.
    File(TableFile),
}

/// The data file a table draws: `"data.csv", columns=["name", …]`.
#[derive(Clone, Debug, PartialEq)]
pub struct TableFile {
    /// The path as written, empty when it isn't a string.
    pub path: String,
    pub path_span: Span,
    /// The columns drawn, in order; `None` for all.
    pub columns: Option<Vec<Quoted>>,
}

/// A table's rows, each of as many cells. How its merged cells and rows
/// fit is checked by [`Grid::check`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Grid {
    pub columns: usize,
    /// How many of `rows`, from the first, are the header.
    pub headers: usize,
    pub rows: Vec<GridRow>,
    /// What the table's body holds that isn't drawn, in order: each cell
    /// past its last column, with the `;` before it, and each line that is
    /// no row.
    pub omitted: Vec<Span>,
}

impl Grid {
    /// Every cell, row by row.
    pub fn cells(&self) -> impl Iterator<Item = &Cell> {
        self.rows.iter().flat_map(|r| &r.cells)
    }
}

/// `@header(a; b)` or `@row(a; b)`.
#[derive(Clone, Debug, PartialEq)]
pub struct GridRow {
    pub span: Span,
    pub cells: Vec<Cell>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    /// All of it between its separators, spaces included.
    pub extent: Span,
    /// Without the spaces around it.
    pub span: Span,
    /// None in one joined to another.
    pub content: Vec<Inline>,
    pub place: CellPlace,
}

/// Where a cell is drawn. A cell holding only `<` joins the cell on its
/// left, and one holding only `^` the cell above; what joins makes a
/// rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellPlace {
    /// Here, over this many columns and rows.
    Own { columns: usize, rows: usize },
    /// In the cell at this row, the header's first, and column, which covers
    /// it.
    Joined { row: usize, column: usize },
}

impl CellPlace {
    /// A cell merged with no other.
    pub const ONE: CellPlace = CellPlace::Own { columns: 1, rows: 1 };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ContainerKind {
    Note,
    Tip,
    Warning,
    Important,
    Caution,
    /// A section a reader can fold away.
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

    /// As written in `@callout(…)`.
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

    /// The kind `name` (any case) names.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name().eq_ignore_ascii_case(name))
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
    /// Two spaces or a `\` ending a line.
    HardBreak,
    /// `` `code` ``
    Code {
        code: String,
        content: Span,
    },
    /// `$math$`, in Rin's math syntax.
    Math {
        math: String,
        content: Span,
        /// `math` parsed as inline math. Its spans are offsets into `math`.
        formula: Box<crate::math::Parsed>,
    },
    /// `*emph*` or `_emph_`
    Emph(Vec<Inline>),
    /// `**strong**` or `__strong__`
    Strong(Vec<Inline>),
    /// `~~strike~~`
    Strike(Vec<Inline>),
    /// `==highlight==`
    Highlight(Vec<Inline>),
    /// `~sub~`
    Sub(Vec<Inline>),
    /// `^sup^`
    Sup(Vec<Inline>),
    /// `{red}…{/}`, or `{bg:red}…{/}` for a background.
    Color {
        color: Color,
        background: bool,
        children: Vec<Inline>,
    },
    /// `[text](url "title")`, or `<url>`.
    Link {
        url: String,
        title: Option<String>,
        children: Vec<Inline>,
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
    /// The inlines this one styles or links.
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
            BlockKind::DefList(items) => {
                for item in items {
                    each_block(std::slice::from_ref(&item.term), f);
                    item.defs.iter().for_each(|d| each_block(&d.blocks, f));
                }
            }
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
        BlockKind::Paragraph(i)
        | BlockKind::Heading { content: i, .. }
        | BlockKind::Container { title: Some(Title { content: i, .. }), .. } => each(i, f),
        BlockKind::Figure(fig) => each(fig.caption_inlines(), f),
        BlockKind::Chart(chart) => each(chart.caption_inlines(), f),
        BlockKind::Plot(plot) => each(plot.caption_inlines(), f),
        BlockKind::Table(t) => {
            each(t.caption_inlines(), f);
            t.grid().into_iter().flat_map(Grid::cells).for_each(|c| each(&c.content, f));
        }
        _ => {}
    });
}

/// The plain text of some inlines, without any markup.
pub fn plain_text(inlines: &[Inline]) -> String {
    let mut out = String::new();
    // A level at a time, without recursion: styles nest deep.
    let mut levels = vec![inlines.iter()];
    while let Some(level) = levels.last_mut() {
        let Some(i) = level.next() else {
            levels.pop();
            continue;
        };
        match &i.kind {
            InlineKind::Text(t) => out.push_str(t),
            InlineKind::Escape(c) => out.push(*c),
            InlineKind::SoftBreak | InlineKind::HardBreak => out.push(' '),
            InlineKind::Code { code, .. } => out.push_str(code),
            InlineKind::Math { math, .. } => out.push_str(math),
            InlineKind::Ref(l) => {
                out.push('@');
                out.push_str(l);
            }
            InlineKind::FootnoteRef(_) | InlineKind::Cite(_) => {}
            _ => levels.push(i.children().iter()),
        }
    }
    out
}
