//! Rin's listing: every type an [`Analysis`](crate::Analysis) holds, with
//! the codec of each field (design §12.1). Its descriptor is what a frame
//! carries and a receiver compares byte for byte, so reordering, renaming
//! or retyping anything here changes the format and is rejected by a build
//! that differs.
//!
//! Two roots share the listing: an analysis, whose root text is the
//! document, and a formula on its own, whose root text is its source.
//!
//! Spans of the document are `span`s, checked against the root text by the
//! codec. Spans inside a formula are offsets into its own source, so they
//! are `Local` pairs, which Rin's validation checks against that source.

use std::collections::HashMap;
use std::sync::OnceLock;

use super::codec::{Bits32, Bool, Boxed, Char, Local, Nat, Opt, Pair, Seq, Span, Str, Sym, Table as SymbolTable};
use super::schema::wire;
use crate::math::library::{self, Entry as MathEntry};
use crate::{analysis, ast, color, diagnostic, front_matter, math, scope, semantics, sources};

/// The math library's entries, as a symbol table: the ASCII operators,
/// `,`, then the named entries, each by its name.
pub(crate) struct MathEntries;

impl MathEntries {
    fn all() -> &'static [&'static MathEntry] {
        static ALL: OnceLock<Vec<&MathEntry>> = OnceLock::new();
        ALL.get_or_init(|| library::ASCII.iter().chain([library::COMMA]).chain(library::NAMED).collect())
    }

    fn indices() -> &'static HashMap<&'static str, u64> {
        static INDICES: OnceLock<HashMap<&str, u64>> = OnceLock::new();
        INDICES.get_or_init(|| Self::all().iter().zip(0..).map(|(e, i)| (e.name, i)).collect())
    }
}

impl SymbolTable for MathEntries {
    type T = &'static MathEntry;
    const NAME: &str = "math";
    const INDEX: u64 = 0;
    fn names() -> Vec<&'static str> {
        Self::all().iter().map(|e| e.name).collect()
    }
    fn get(i: u64) -> Option<&'static MathEntry> {
        usize::try_from(i).ok().and_then(|i| Self::all().get(i).copied())
    }
    fn index(v: &&'static MathEntry) -> u64 {
        // Every entry comes from the library's tables, where names are
        // unique.
        Self::indices()[v.name]
    }
}

wire! {
    tables [MathEntries];

    root AnalysisRoot for analysis::Analysis {
        text: Text,
        document: Document,
        semantics: Semantics,
        diagnostics: Seq<Diagnostic>,
        scopes: Seq<Scope>,
    }
    limits { nodes: 1 << 26, depth: 4096, alloc: 1 << 31 }

    root FormulaRoot for math::Standalone { source: Text, mode: Mode, parsed: Parsed }
    limits { nodes: 1 << 26, depth: 4096, alloc: 1 << 31 }

    struct Scope for scope::Scope { kind: ScopeKind, parent: Opt<Nat<usize>>, open: Span, content: Span, close: Opt<Span> }
    enum ScopeKind for scope::ScopeKind {
        0 Root,
        1 FrontMatter,
        2 CodeBlock,
        3 MathBlock,
        4 Container,
        5 Source,
        6 Figure,
        7 References,
        8 Citation,
        9 Reference,
        10 String,
        11 List,
        12 Call,
        13 Format,
        14 Code,
        15 Math,
        16 Emphasis,
        17 Strong,
        18 Strike,
        19 Highlight,
        20 Subscript,
        21 Superscript,
        22 Color,
        23 LinkText,
        24 Destination,
        25 Autolink,
        26 MathText,
        27 MathBrackets,
        28 MathGroup,
        29 MathArguments,
        30 BlockArguments,
        31 Chart,
        32 Series,
        33 Title,
        34 Plot,
        35 Table,
        36 Row,
    }

    struct Diagnostic for diagnostic::Diagnostic { severity: Severity, span: Span, message: Str, help: Opt<Str> }
    enum Severity for diagnostic::Severity { 0 Error, 1 Warning }

    struct Document for ast::Document { front_matter: Opt<FrontMatter>, blocks: Seq<Block>, labels: Seq<Label> }
    struct Label for ast::Label { name: Str, span: Span }
    struct FrontMatter for ast::FrontMatter { span: Span, entries: Seq<Entry> }
    struct Entry for ast::Entry { key: Str, value: Str, value_span: Span }
    struct Block for ast::Block { kind: BlockKind, span: Span }
    enum BlockKind for ast::BlockKind {
        0 Paragraph(inlines: Seq<Inline>),
        1 Heading { level: Nat<u8>, content: Seq<Inline>, label: Opt<Str> },
        2 Figure(figure: Figure),
        3 CodeBlock { lang: Str, code: Str, code_span: Span },
        4 MathBlock { math: Str, content: Span, label: Opt<Str>, formula: Parsed },
        5 Quote(blocks: Seq<Block>),
        6 List(list: List),
        7 DefList(items: Seq<DefItem>),
        8 Table(table: Table),
        9 Container { kind: Opt<ContainerKind>, title: Opt<Title>, label: Opt<Str>, blocks: Seq<Block> },
        10 FootnoteDef { id: Str, blocks: Seq<Block> },
        11 ThematicBreak,
        12 PageBreak,
        13 Source(source: Source),
        14 References,
        15 Chart(chart: Chart),
        16 Plot(plot: Boxed<Plot>),
    }
    struct Title for ast::Title { content: Seq<Inline>, span: Span }
    struct Figure for ast::Figure {
        path: Str,
        path_span: Span,
        caption: Opt<Caption>,
        width: Opt<Size>,
        height: Opt<Size>,
        label: Opt<Str>,
    }
    struct Chart for ast::Chart {
        path: Str,
        path_span: Span,
        axis: Opt<Axis>,
        caption: Opt<Caption>,
        xlabel: Opt<Quoted>,
        ylabel: Opt<Quoted>,
        width: Opt<Size>,
        height: Opt<Size>,
        label: Opt<Str>,
        series: Seq<Series>,
    }
    enum Axis for ast::Axis { 0 X(column: Quoted), 1 Category(column: Quoted) }
    struct Series for ast::Series {
        kind: SeriesKind,
        column: Quoted,
        label: Opt<Quoted>,
        color: Opt<Pair<Color, Span>>,
        span: Span,
    }
    enum SeriesKind for ast::SeriesKind { 0 Bar, 1 Line, 2 Pie, 3 Scatter }
    struct Plot for ast::Plot {
        xmin: Opt<Bound>,
        xmax: Opt<Bound>,
        ymin: Opt<Bound>,
        ymax: Opt<Bound>,
        caption: Opt<Caption>,
        xlabel: Opt<Quoted>,
        ylabel: Opt<Quoted>,
        width: Opt<Size>,
        height: Opt<Size>,
        label: Opt<Str>,
        functions: Seq<PlotFunction>,
    }
    struct Bound for ast::Bound { value: Str, span: Span }
    struct PlotFunction for ast::PlotFunction { name: Char, math: Str, span: Span, formula: Parsed }
    struct Quoted for ast::Quoted { value: Str, span: Span }
    enum Caption for ast::Caption { 0 Text { text: Str, span: Span }, 1 Format { inlines: Seq<Inline>, span: Span } }
    struct Size for ast::Size { value: Str, span: Span }
    struct Cited for ast::Cited { source: Str, source_span: Span, args: Seq<Arg>, span: Span }
    struct Source for ast::Source { id: Str, id_span: Span, fields: Seq<Arg> }
    struct Arg for ast::Arg { key: Opt<Str>, value: Value, span: Span }
    struct Value for ast::Value { kind: ValueKind, span: Span }
    enum ValueKind for ast::ValueKind {
        0 Name(name: Str),
        1 Str(s: Str),
        2 Number(n: Str),
        3 List(values: Seq<Value>),
        4 Call { name: Str, args: Seq<Arg> },
        5 Format(inlines: Seq<Inline>),
    }
    struct List for ast::List { ordered: Bool, start: Nat<u64>, tight: Bool, items: Seq<ListItem> }
    struct ListItem for ast::ListItem { span: Span, marker: Span, task: Opt<Bool>, blocks: Seq<Block> }
    struct DefItem for ast::DefItem { term: Block, defs: Seq<Definition> }
    struct Definition for ast::Definition { span: Span, marker: Span, blocks: Seq<Block> }
    enum Align for ast::Align { 0 Left, 1 Center, 2 Right }
    struct Table for ast::Table {
        content: TableContent,
        aligns: Seq<Align>,
        align_span: Opt<Span>,
        caption: Opt<Caption>,
        label: Opt<Str>,
    }
    enum TableContent for ast::TableContent { 0 Rows(grid: Grid), 1 File(file: TableFile) }
    struct TableFile for ast::TableFile { path: Str, path_span: Span, columns: Opt<Seq<Quoted>> }
    struct Grid for ast::Grid { columns: Nat<usize>, headers: Nat<usize>, rows: Seq<GridRow>, omitted: Seq<Span> }
    struct GridRow for ast::GridRow { span: Span, cells: Seq<Cell> }
    struct Cell for ast::Cell { extent: Span, span: Span, content: Seq<Inline>, place: CellPlace }
    enum CellPlace for ast::CellPlace {
        0 Own { columns: Nat<usize>, rows: Nat<usize> },
        1 Joined { row: Nat<usize>, column: Nat<usize> },
    }
    enum ContainerKind for ast::ContainerKind {
        0 Note,
        1 Tip,
        2 Warning,
        3 Important,
        4 Caution,
        5 Details,
        6 Theorem,
        7 Lemma,
        8 Definition,
        9 Proof,
        10 Example,
    }
    struct Inline for ast::Inline { kind: InlineKind, span: Span }
    enum InlineKind for ast::InlineKind {
        0 Text(text: Str),
        1 Escape(c: Char),
        2 SoftBreak,
        3 HardBreak,
        4 Code { code: Str, content: Span },
        5 Math { math: Str, content: Span, formula: Boxed<Parsed> },
        6 Emph(children: Seq<Inline>),
        7 Strong(children: Seq<Inline>),
        8 Strike(children: Seq<Inline>),
        9 Highlight(children: Seq<Inline>),
        10 Sub(children: Seq<Inline>),
        11 Sup(children: Seq<Inline>),
        12 Color { color: Color, background: Bool, children: Seq<Inline> },
        13 Link { url: Str, title: Opt<Str>, children: Seq<Inline> },
        14 Ref(label: Str),
        15 Cite(cited: Seq<Cited>),
        16 FootnoteRef(id: Str),
    }
    struct Color for color::Color { r: Nat<u8>, g: Nat<u8>, b: Nat<u8>, a: Nat<u8> }

    enum Mode for math::Mode { 0 Inline, 1 Display }
    struct Parsed for math::Parsed { formula: Formula, diagnostics: Seq<FormulaDiagnostic> }
    struct FormulaDiagnostic for diagnostic::Diagnostic { severity: Severity, span: Local, message: Str, help: Opt<Str> }
    struct Formula for math::ast::Formula { lines: Seq<Line> }
    struct Line for math::ast::Line { expr: Expr, continues: Bool }
    struct Expr for math::ast::Expr { kind: ExprKind, span: Local }
    struct Op for math::ast::Op { entry: Sym<MathEntries>, span: Local }
    enum ExprKind for math::ast::ExprKind {
        0 Number(n: Str),
        1 Letter(c: Char),
        2 Symbol(entry: Sym<MathEntries>),
        3 Text(text: Str),
        4 Escape(c: Char),
        5 Lone(entry: Sym<MathEntries>),
        6 Juxt(items: Seq<Expr>),
        7 Frac { num: Boxed<Expr>, den: Boxed<Expr> },
        8 Scripts { base: Boxed<Expr>, sub: Opt<Boxed<Expr>>, sup: Opt<Boxed<Expr>> },
        9 Postfix { base: Boxed<Expr>, op: Postfix },
        10 Signed { sign: Op, operand: Boxed<Expr> },
        11 Group(inner: Boxed<Expr>),
        12 Fenced { open: Char, close: Char, body: Opt<Boxed<Expr>> },
        13 Call { entry: Sym<MathEntries>, rows: Seq<Seq<Expr>> },
        14 Differential(of: Opt<Boxed<Expr>>),
        15 Large { op: Sym<MathEntries>, sub: Opt<Boxed<Expr>>, sup: Opt<Boxed<Expr>>, body: Boxed<Expr> },
        16 Infix { first: Opt<Boxed<Expr>>, rest: Seq<Pair<Op, Expr>> },
        17 Error,
        18 Apply { head: Boxed<Expr>, arg: Boxed<Expr> },
    }
    enum Postfix for math::ast::Postfix { 0 Primes(n: Nat<u8>), 1 Factorial }

    struct Semantics for semantics::Semantics {
        numbered: Seq<Numbered>,
        targets: Seq<Target>,
        footnotes: Seq<Footnote>,
        settings: Settings,
        citations: Seq<Citation>,
        listed: Seq<Listed>,
        anchors: Seq<Anchor>,
    }
    struct Numbered for semantics::Numbered { at: Nat<usize>, kind: Kind, number: Seq<Nat<u32>> }
    enum Kind for semantics::Kind { 0 Heading, 1 Figure, 2 Table, 3 Equation, 4 Environment(kind: ContainerKind) }
    struct Target for semantics::Target { label: Str, at: Nat<usize>, refers: Refers }
    enum Refers for semantics::Refers { 0 Number { kind: Kind, number: Seq<Nat<u32>> }, 1 Title(title: Str) }
    struct Footnote for semantics::Footnote { id: Str, definition: Span, number: Opt<Nat<u32>> }
    struct Settings for front_matter::Settings {
        title: Opt<Str>,
        subtitle: Opt<Str>,
        author: Opt<Str>,
        date: Opt<Str>,
        abstract_: Opt<Str>,
        toc: Bool,
        numbering: Bool,
        paper: Paper,
        lang: Opt<Str>,
        font: Opt<Str>,
        font_size: Opt<Bits32>,
        citation_style: CitationStyle,
    }
    enum Paper for front_matter::Paper { 0 A4, 1 Letter }
    enum CitationStyle for sources::CitationStyle { 0 Ieee }
    struct Citation for semantics::Citation { at: Nat<usize>, cited: Seq<Cite> }
    struct Cite for semantics::Cite { id: Str, resolved: Opt<Resolved>, locator: Opt<Locator> }
    struct Resolved for semantics::Resolved { declaration: Nat<usize>, position: Nat<u32> }
    struct Locator for sources::Locator { kind: LocatorKind, value: Str }
    enum LocatorKind for sources::LocatorKind { 0 Page, 1 Chapter, 2 Section }
    struct Listed for semantics::Listed { id: Str, declaration: Nat<usize> }
    struct Anchor for semantics::Anchor { at: Nat<usize>, label: Opt<Str>, slug: Str }
}
