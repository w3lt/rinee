//! The live view: renders a document to HTML for the editing surface.
//!
//! Every byte of source text appears in exactly one *run*, a leaf
//! `<span data-o="N">` whose `N` is the run's offset relative to its top-level
//! view block. That makes caret positions map exactly between the DOM and the
//! source. Syntax markers are runs with class `mk`; CSS hides them unless
//! their element has class `on`, which the renderer sets on every node that
//! touches the selection. That is how syntax appears around the caret only.
//!
//! A few constructs are replaced by *widgets* while the caret is outside them
//! (rendered math, images, a file's table, a task's box). Widgets are
//! `contenteditable=false` and carry `data-ws`/`data-we`: the source range
//! they stand for. What clicking one does is the element's (see `interact`).
//!
//! A table with rows of its own is drawn with the caret in it too: each
//! cell (`data-cell="row,column"`) holds the runs of its text, to be edited
//! there. Its syntax isn't in the page, nor is the `\` of an escape in a
//! cell: the run of the character after it has `data-e`. The table's element
//! has where it starts and ends, `data-ts` and `data-te`. One the host has
//! open (see [`Resources::open`]) is a run of its source instead.

use std::fmt::Write as _;
use std::ops::Range;

use rinc::ast::*;

/// A word of more letters may break in a table's cell, one of about 6 em:
/// the PDF breaks no narrower one.
const LONG_WORD: usize = 12;

/// An image the webview can show.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    /// A URL it loads.
    pub src: String,
    /// Its size in pixels, wide then high, if known.
    pub size: Option<(u32, u32)>,
}

/// Renderings the view gets from outside the core (the host loads images
/// from disk).
pub trait Resources {
    /// SVG markup for a formula, its source `math` parsed as `parsed`, if
    /// already available.
    fn math_svg(&self, _math: &str, _parsed: &rinc::math::Parsed, _display: bool) -> Option<String> {
        None
    }

    /// What is wrong within `span` of the source: its first error, as the
    /// host reports it. A formula, image, reference, footnote or `#` link
    /// with one is marked, and says it on hover.
    fn error_at(&self, _span: &Range<usize>) -> Option<String> {
        None
    }

    /// The image at `path`, as an image writes it, if available.
    fn image(&self, _path: &str) -> Option<Image> {
        None
    }

    /// The chart or plot whose block's source is `source`, drawn as SVG as
    /// the PDF draws it, or the rows of the table it is, if available; a
    /// chart or table from the data file `path`.
    fn chart(&self, _source: &str, _path: Option<&str>) -> Option<String> {
        None
    }

    /// The body text's size in points, which `em` sizes are measured in.
    fn em(&self) -> f32 {
        crate::pdf::em(&Default::default())
    }

    /// How the citation starting at `start` reads in the citation style
    /// (`[1]`), if citations are set.
    fn citation(&self, _start: usize) -> Option<String> {
        None
    }

    /// The entries `@references()` lists, if citations are set.
    fn entries(&self) -> &[crate::cite::Entry] {
        &[]
    }

    /// What `@ref(label)` refers to.
    fn reference(&self, _label: &str) -> RefTarget {
        RefTarget::Unknown
    }

    /// What footnote `id` is.
    fn footnote(&self, _id: &str) -> NoteTarget {
        NoteTarget::Unknown
    }

    /// Whether a heading has `anchor` as its label or slug, for `#anchor`
    /// links (see `outline::anchors`).
    fn has_anchor(&self, _anchor: &str) -> bool {
        true
    }

    /// Whether the table starting at `start` shows its source, not its
    /// cells.
    fn open(&self, _start: usize) -> bool {
        false
    }

    /// How the numbered block starting at `start` is labeled ("1.2",
    /// "Table 1", "(3)"; see `refs::Numbering`), if numbers are shown.
    fn number(&self, _start: usize) -> Option<String> {
        None
    }
}

/// What a reference points to, as far as the host knows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RefTarget {
    /// References are not resolved: show them as written.
    Unknown,
    /// Nothing has that label.
    Missing,
    /// How the reference reads, e.g. "Table 2".
    Text(String),
}

/// What a footnote reference points to, as far as the host knows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoteTarget {
    /// Footnotes are not resolved, or this one has no number: show it as
    /// written.
    Unknown,
    /// No footnote has that id.
    Missing,
    /// The footnote's number and its text.
    Note(usize, String),
}

/// The rows of a table drawn from a file, as [`Renderer::table`] shows a
/// table's own: its cells' text as it is.
pub(crate) fn data_table(table: &crate::tables::Resolved) -> String {
    let mut out = String::from("<span class=\"scroll\"><table>");
    for (i, row) in table.rows().enumerate() {
        let tag = if i == 0 { "th" } else { "td" };
        out.push_str(match i {
            0 => "<thead><tr>",
            _ => "<tr>",
        });
        for (column, (text, align)) in row.zip(table.aligns()).enumerate() {
            open_cell(&mut out, tag, (1, 1), *align, text, &format!(" data-cell=\"{i},{column}\""));
            let lines: Vec<String> = crate::tables::lines(text).map(escape).collect();
            let _ = write!(out, "{}</{tag}>", lines.join("<br>"));
        }
        out.push_str(if i == 0 { "</tr></thead><tbody>" } else { "</tr>" });
    }
    out.push_str("</tbody></table></span>");
    out
}

/// Opens the `tag` of a table's cell over so many columns and rows, its
/// text `text`, with the attributes `attrs` besides (each with a space
/// before it).
fn open_cell(out: &mut String, tag: &str, (columns, rows): (usize, usize), align: Align, text: &str, attrs: &str) {
    let _ = write!(out, "<{tag}{attrs}");
    if columns > 1 {
        let _ = write!(out, " colspan=\"{columns}\"");
    }
    if rows > 1 {
        let _ = write!(out, " rowspan=\"{rows}\"");
    }
    // As in the PDF, only a long word breaks to make room.
    if text.split_whitespace().any(|word| word.chars().count() > LONG_WORD) {
        out.push_str(" class=\"long\"");
    }
    let align = match align {
        Align::Left => "left",
        Align::Center => "center",
        Align::Right => "right",
    };
    let _ = write!(out, " style=\"text-align:{align}\">");
}

/// Renders everything from source, with no widgets for math or images.
pub struct NoResources;

impl Resources for NoResources {}

/// A top-level piece of the view: a block or a blank line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewBlock {
    pub span: Span,
    /// The block's element. Offsets inside are relative to `span.start`, so
    /// an unchanged block keeps identical HTML when text before it changes.
    pub html: String,
}

/// What a top-level piece of the view shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PieceKind {
    FrontMatter,
    /// Index into `Document::blocks`.
    Block(usize),
    Blank,
}

/// A top-level piece of the view, before rendering.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub span: Span,
    pub kind: PieceKind,
}

/// Splits the document into view pieces: blocks and the blank lines
/// between them.
pub fn layout(src: &str, doc: &Document) -> Vec<Piece> {
    let mut items: Vec<Piece> = Vec::new();
    if let Some(fm) = &doc.front_matter {
        items.push(Piece { span: fm.span.clone(), kind: PieceKind::FrontMatter });
    }
    items.extend(doc.blocks.iter().enumerate().map(|(i, b)| Piece { span: b.span.clone(), kind: PieceKind::Block(i) }));

    let mut out = Vec::new();
    let mut pos = 0;
    let mut first = true;
    for item in items {
        blank_lines(src, pos..item.span.start, first, false, &mut out);
        pos = item.span.end;
        out.push(item);
        first = false;
    }
    blank_lines(src, pos..src.len(), first, true, &mut out);
    out
}

/// Renders one piece. Offsets inside are relative to the piece start, so a
/// piece renders identically wherever it is in the document.
pub fn render_piece(src: &str, doc: &Document, piece: &Piece, sel: Range<usize>, res: &dyn Resources) -> String {
    let mut r = Renderer { src, base: piece.span.start, sel, res, out: String::new(), in_cell: false };
    match piece.kind {
        PieceKind::Block(i) => r.block(&doc.blocks[i], true),
        PieceKind::FrontMatter => r.front_matter(&piece.span),
        PieceKind::Blank => {
            let text = &src[piece.span.clone()];
            let _ = write!(r.out, "<div class=\"b blank\"><span data-o=\"0\">{}</span><br></div>", escape(text));
        }
    }
    r.out
}

/// Whether a piece's rendering depends on the selection, and how: the
/// selection relative to the piece when they touch.
pub fn selection_key(piece: &Piece, sel: &Range<usize>) -> Option<(usize, usize)> {
    let span = &piece.span;
    (sel.start <= span.end && sel.end >= span.start).then(|| {
        (
            sel.start.saturating_sub(span.start).min(span.len() + 1),
            sel.end.saturating_sub(span.start).min(span.len() + 1),
        )
    })
}

/// Whether a task's marker (`- [ ]`) shows as source, not as a box: when
/// the selection touches it, but not when the caret is just after it, at
/// the start of the item's content, which it edits. The line's start, or
/// anywhere in the marker, shows it, to be edited as text.
pub(crate) fn task_marker_revealed(marker: &Range<usize>, sel: &Range<usize>) -> bool {
    sel.start < marker.end && sel.end >= marker.start
}

/// Renders the document for the editor, given the current selection.
pub fn render(src: &str, doc: &Document, sel: Range<usize>, res: &dyn Resources) -> Vec<ViewBlock> {
    layout(src, doc)
        .iter()
        .map(|p| ViewBlock { span: p.span.clone(), html: render_piece(src, doc, p, sel.clone(), res) })
        .collect()
}

/// Adds a blank-line piece for every blank line in the gap between blocks.
fn blank_lines(src: &str, gap: Span, at_start: bool, at_end: bool, out: &mut Vec<Piece>) {
    let text = &src[gap.clone()];
    let parts: Vec<&str> = text.split('\n').collect();
    let mut offset = gap.start;
    for (i, part) in parts.iter().enumerate() {
        let span = offset..offset + part.len();
        offset = span.end + 1;
        // Between blocks, the first part ends the previous block's line and
        // the last part starts the next block's line.
        let is_line = if at_start && at_end {
            true
        } else if at_start {
            i + 1 < parts.len()
        } else if at_end {
            i > 0
        } else {
            i > 0 && i + 1 < parts.len()
        };
        if is_line || !part.is_empty() && i == 0 && !at_start {
            out.push(Piece { span, kind: PieceKind::Blank });
        }
    }
}

struct Renderer<'a> {
    src: &'a str,
    base: usize,
    sel: Range<usize>,
    res: &'a dyn Resources,
    out: String,
    /// Whether what is rendered is a table's cell, on one line whatever its
    /// source is on.
    in_cell: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Gap {
    /// Syntax, hidden unless the parent is active; newlines stay visible.
    Marker,
    /// Syntax including any newlines (whole delimiter lines).
    MarkerLines,
    /// Visible text (indentation, newlines).
    Plain,
}

impl Renderer<'_> {
    fn active(&self, span: &Span) -> bool {
        self.sel.start <= span.end && self.sel.end >= span.start
    }

    fn on(&self, span: &Span) -> &'static str {
        if self.active(span) { " on" } else { "" }
    }

    /// A `title` attribute saying what is wrong within `span`, if anything.
    fn error_title(&self, span: &Span) -> String {
        self.res.error_at(span).map(|e| format!(" title=\"{}\"", escape(&e))).unwrap_or_default()
    }

    fn rel(&self, pos: usize) -> usize {
        pos - self.base
    }

    fn run(&mut self, span: Span, class: &str) {
        if span.is_empty() {
            return;
        }
        let mut text = escape(&self.src[span.clone()]);
        if self.in_cell {
            // As many bytes, so offsets in it stay.
            text = text.replace('\n', " ");
        }
        let o = self.rel(span.start);
        if class.is_empty() {
            let _ = write!(self.out, "<span data-o=\"{o}\">{text}</span>");
        } else {
            let _ = write!(self.out, "<span class=\"{class}\" data-o=\"{o}\">{text}</span>");
        }
    }

    /// Code at `span`, highlighted as `lang`, in a `class` wrapper: one run
    /// per highlighted token.
    fn code(&mut self, span: Span, lang: &str, class: &str) {
        if span.is_empty() {
            return;
        }
        let _ = write!(self.out, "<span class=\"{class}\">");
        let mut pos = span.start;
        for (r, token) in crate::highlight::highlight(lang, &self.src[span.clone()]) {
            let r = span.start + r.start..span.start + r.end;
            self.run(pos..r.start, "");
            pos = r.end;
            self.run(r, token.class());
        }
        self.run(pos..span.end, "");
        self.out.push_str("</span>");
    }

    fn gap(&mut self, span: Span, kind: Gap) {
        match kind {
            Gap::Plain => self.run(span, ""),
            Gap::MarkerLines => self.run(span, "mk"),
            Gap::Marker => {
                let mut start = span.start;
                for (i, c) in self.src[span.clone()].char_indices() {
                    if c == '\n' {
                        let nl = span.start + i;
                        self.run(start..nl, "mk");
                        self.run(nl..nl + 1, "");
                        start = nl + 1;
                    }
                }
                self.run(start..span.end, "mk");
            }
        }
    }

    /// Opens a widget standing for `span`, with the attributes `attrs`
    /// besides (each with a space before it).
    fn widget_open(&mut self, tag: &str, class: &str, span: &Span, attrs: &str) {
        let _ = write!(
            self.out,
            "<{tag} class=\"w {class}\" contenteditable=\"false\" data-ws=\"{}\" data-we=\"{}\"{attrs}>",
            self.rel(span.start),
            self.rel(span.end)
        );
    }

    /// `inlines`, not from the source, as HTML: an entry of the list.
    fn text_html(&self, inlines: &[Inline]) -> String {
        let mut out = String::new();
        for i in inlines {
            let wrap = |tag: &str, out: &mut String| {
                let _ = write!(out, "<{tag}>{}</{tag}>", self.text_html(i.children()));
            };
            match &i.kind {
                InlineKind::Text(t) => out.push_str(&escape(t)),
                InlineKind::Escape(c) => out.push_str(&escape(&c.to_string())),
                InlineKind::SoftBreak => out.push(' '),
                InlineKind::HardBreak => out.push_str("<br>"),
                InlineKind::Color { color, background, .. } => {
                    let style = color_style(*color, *background);
                    let _ = write!(out, "<span style=\"{style}\">{}</span>", self.text_html(i.children()));
                }
                InlineKind::Emph(_) => wrap("em", &mut out),
                InlineKind::Strong(_) => wrap("strong", &mut out),
                InlineKind::Strike(_) => wrap("s", &mut out),
                InlineKind::Highlight(_) => wrap("mark", &mut out),
                InlineKind::Sub(_) => wrap("sub", &mut out),
                InlineKind::Sup(_) => wrap("sup", &mut out),
                InlineKind::Code { code, .. } => {
                    let _ = write!(out, "<code class=\"i\">{}</code>", escape(code));
                }
                InlineKind::Math { math, formula, .. } => match self.res.math_svg(math, formula, false) {
                    Some(svg) => out.push_str(&svg),
                    None => out.push_str(&escape(math)),
                },
                _ => out.push_str(&self.text_html(i.children())),
            }
        }
        out
    }

    fn front_matter(&mut self, span: &Span) {
        let _ = write!(self.out, "<div class=\"b frontmatter{}\" spellcheck=\"false\">", self.on(span));
        self.run(span.clone(), "");
        self.out.push_str("</div>");
    }

    fn block(&mut self, b: &Block, top: bool) {
        let (tag, base) = if top { ("div", "b") } else { ("span", "nb") };
        let class = match &b.kind {
            BlockKind::Paragraph(_) => "p".to_owned(),
            BlockKind::Heading { level, .. } => format!("h h{level}"),
            BlockKind::Figure(_) => "figure".to_owned(),
            BlockKind::CodeBlock { .. } => "code".to_owned(),
            BlockKind::MathBlock { .. } => "mathblock".to_owned(),
            BlockKind::Quote(_) => "quote".to_owned(),
            BlockKind::List(l) => if l.ordered { "list ol" } else { "list ul" }.to_owned(),
            BlockKind::DefList(_) => "dl".to_owned(),
            BlockKind::Table(_) => "table".to_owned(),
            BlockKind::Container { kind, .. } => {
                let kind = shown_kind(*kind);
                format!("{} {}", if kind.is_callout() { "callout" } else { "env" }, kind.name())
            }
            BlockKind::FootnoteDef { .. } => "fndef".to_owned(),
            BlockKind::ThematicBreak => "hr".to_owned(),
            BlockKind::PageBreak => "pagebreak".to_owned(),
            BlockKind::Source(_) => "source".to_owned(),
            BlockKind::Chart(_) => "chart".to_owned(),
            BlockKind::Plot(_) => "plot".to_owned(),
            BlockKind::References => "references".to_owned(),
        };
        let num = self.res.number(b.span.start);
        // A figure's image, when drawn, with its caption under it; a chart's
        // drawing, when drawn and its source has nothing wrong.
        let image = match &b.kind {
            BlockKind::Figure(f) if !self.active(&b.span) => self.res.image(&f.path),
            _ => None,
        };
        let chart = match &b.kind {
            BlockKind::Chart(_) | BlockKind::Plot(_) if self.active(&b.span) => None,
            BlockKind::Table(Table { content: TableContent::File(_), .. }) if self.res.open(b.span.start) => None,
            BlockKind::Chart(_)
            | BlockKind::Plot(_)
            | BlockKind::Table(Table { content: TableContent::File(_), .. })
                if self.res.error_at(&b.span).is_none() =>
            {
                let path = match &b.kind {
                    BlockKind::Chart(c) => Some(c.path.as_str()),
                    BlockKind::Table(t) => t.file().map(|f| f.path.as_str()),
                    _ => None,
                };
                self.res.chart(&self.src[b.span.clone()], path)
            }
            _ => None,
        };
        let extra = match (&b.kind, &num) {
            (BlockKind::Heading { .. } | BlockKind::MathBlock { .. }, Some(n)) => {
                format!(" data-num=\"{}\"", escape(n))
            }
            // Under its source, its number, then its caption, as plain text.
            (BlockKind::Figure(Figure { caption, .. }), _) if image.is_none() => {
                source_caption(caption, num.as_deref())
            }
            (BlockKind::Chart(Chart { caption, .. }), _) if chart.is_none() => source_caption(caption, num.as_deref()),
            (BlockKind::Plot(p), _) if chart.is_none() => source_caption(&p.caption, num.as_deref()),
            _ => String::new(),
        };
        // Code and math are not prose to spell-check.
        let spell = match b.kind {
            BlockKind::CodeBlock { .. }
            | BlockKind::MathBlock { .. }
            | BlockKind::Source(_)
            | BlockKind::Chart(_)
            | BlockKind::Plot(_)
            | BlockKind::References => " spellcheck=\"false\"",
            _ => "",
        };
        let _ = write!(self.out, "<{tag} class=\"{base} {class}{}\"{extra}{spell}>", self.on(&b.span));
        match &b.kind {
            BlockKind::Paragraph(inl) | BlockKind::Heading { content: inl, .. } => {
                self.inlines(inl, b.span.clone(), Gap::Marker);
            }
            BlockKind::Figure(f) => self.figure(f, &b.span, num.as_deref(), image),
            BlockKind::Chart(c) => self.chart(c.caption.as_ref(), &b.span, num.as_deref(), chart),
            BlockKind::Plot(p) => self.chart(p.caption.as_ref(), &b.span, num.as_deref(), chart),
            BlockKind::CodeBlock { code_span, lang, .. } => {
                self.gap(b.span.start..code_span.start, Gap::MarkerLines);
                let class = if lang.is_empty() { "src".to_owned() } else { format!("src lang-{}", attr_token(lang)) };
                self.code(code_span.clone(), lang, &class);
                self.gap(code_span.end..b.span.end, Gap::MarkerLines);
            }
            BlockKind::MathBlock { math, content, formula, .. } => {
                // Typeset away from the caret when nothing is wrong with its
                // opener: an `@math(` left open holds no formula, and the text
                // it runs over shows. What is wrong with the formula keeps it
                // from being typeset.
                let away = !self.active(&b.span);
                let opener_error = away.then(|| self.res.error_at(&(b.span.start..content.start))).flatten();
                let drawn = away && opener_error.is_none();
                let svg = drawn.then(|| self.res.math_svg(math, formula, true)).flatten();
                let formula = if content.is_empty() { b.span.clone() } else { content.clone() };
                match svg {
                    Some(svg) => {
                        self.widget_open("span", "math display", &b.span, "");
                        self.out.push_str(&svg);
                        self.out.push_str("</span>");
                    }
                    // What is wrong with its lines, or else with its opener.
                    None => match away.then(|| self.res.error_at(&formula)).flatten().or(opener_error) {
                        Some(error) => {
                            let _ = write!(self.out, "<span class=\"math-error\" title=\"{}\">", escape(&error));
                            self.run(b.span.clone(), "src");
                            self.out.push_str("</span>");
                        }
                        None => self.run(b.span.clone(), "src"),
                    },
                }
            }
            BlockKind::Quote(blocks) => self.blocks(blocks, b.span.clone(), Gap::Marker),
            BlockKind::List(l) => {
                let mut pos = b.span.start;
                for item in &l.items {
                    self.gap(pos..item.span.start, Gap::Plain);
                    self.list_item(item, l.ordered);
                    pos = item.span.end;
                }
                self.gap(pos..b.span.end, Gap::Plain);
            }
            BlockKind::DefList(items) => {
                let mut pos = b.span.start;
                for it in items {
                    self.gap(pos..it.term.span.start, Gap::Plain);
                    self.block(&it.term, false);
                    pos = it.term.span.end;
                    for d in &it.defs {
                        self.gap(pos..d.span.start, Gap::Plain);
                        let _ = write!(self.out, "<span class=\"dd{}\">", self.on(&d.span));
                        self.run(d.marker.clone(), "dm");
                        self.blocks(&d.blocks, d.marker.end..d.span.end, Gap::Plain);
                        self.out.push_str("</span>");
                        pos = d.span.end;
                    }
                }
                self.gap(pos..b.span.end, Gap::Plain);
            }
            BlockKind::Table(t) => match &t.content {
                TableContent::File(_) => match chart {
                    Some(rows) => {
                        let at = (self.rel(b.span.start), self.rel(b.span.end));
                        let attrs = format!(" data-ts=\"{}\" data-te=\"{}\"", at.0, at.1);
                        self.widget_open("span", "table cells", &b.span, &attrs);
                        self.figure_caption(t.caption.as_ref(), num.as_deref(), None);
                        let _ = write!(self.out, "{rows}</span>");
                    }
                    None => self.undrawn(&b.span),
                },
                TableContent::Rows(_) if self.res.open(b.span.start) => self.run(b.span.clone(), "src"),
                // Left open in its arguments, it holds what follows.
                TableContent::Rows(grid) if grid.rows.is_empty() => self.undrawn(&b.span),
                TableContent::Rows(grid) => self.table(t, grid, &b.span, num.as_deref()),
            },
            BlockKind::Container { kind, title, blocks, .. } => {
                self.container(shown_kind(*kind), title.as_ref(), blocks, &b.span, num.as_deref())
            }
            BlockKind::FootnoteDef { id, blocks } => {
                let body_start = blocks.first().map_or(b.span.end, |f| f.span.start);
                // Away from the note its label reads as its number.
                match self.res.footnote(id) {
                    NoteTarget::Note(n, _) => {
                        let _ = write!(self.out, "<span class=\"i fnlabel{}\" data-ref=\"{n}.\">", self.on(&b.span));
                        self.run(b.span.start..body_start, "mk");
                        self.out.push_str("</span>");
                    }
                    _ => self.run(b.span.start..body_start, "fnlabel"),
                }
                self.blocks(blocks, body_start..b.span.end, Gap::Plain);
            }
            BlockKind::ThematicBreak | BlockKind::PageBreak => self.run(b.span.clone(), "rule"),
            // As written.
            BlockKind::Source(_) => self.run(b.span.clone(), "src"),
            // Away from the caret, the list; at it, the source.
            BlockKind::References => {
                let res = self.res;
                let entries = res.entries();
                if self.active(&b.span) || entries.is_empty() {
                    self.run(b.span.clone(), "src");
                } else {
                    self.widget_open("span", "biblio", &b.span, "");
                    for e in entries {
                        let text = self.text_html(&e.text);
                        let _ = write!(
                            self.out,
                            "<span class=\"entry\"><span class=\"label\">{}</span> {text}</span>",
                            escape(&e.label)
                        );
                    }
                    self.out.push_str("</span>");
                }
            }
        }
        let _ = write!(self.out, "</{tag}>");
    }

    /// Renders nested blocks across `span`; text between them is `gap`.
    fn blocks(&mut self, blocks: &[Block], span: Span, gap: Gap) {
        let mut pos = span.start;
        for b in blocks {
            self.gap(pos..b.span.start, gap);
            self.block(b, false);
            pos = b.span.end;
        }
        self.gap(pos..span.end, gap);
    }

    fn list_item(&mut self, item: &ListItem, ordered: bool) {
        let _ = write!(self.out, "<span class=\"li{}\">", self.on(&item.span));
        let class = match item.task {
            Some(true) => "lm task done",
            Some(false) => "lm task",
            None if ordered => "lm num",
            None => "lm bullet",
        };
        let marker = &item.marker;
        match item.task {
            // A task's box, drawn, to be clicked, unless its marker shows.
            Some(done) if !task_marker_revealed(marker, &self.sel) => {
                self.widget_open("span", class, marker, &format!(" role=\"checkbox\" aria-checked=\"{done}\""));
                self.out.push_str("</span>");
            }
            _ => self.run(marker.clone(), class),
        }
        self.blocks(&item.blocks, marker.end..item.span.end, Gap::Plain);
        self.out.push_str("</span>");
    }

    /// A callout: its head (its opener's line, and its title's), what it
    /// holds, its closing line.
    fn container(
        &mut self,
        kind: ContainerKind,
        title: Option<&Title>,
        blocks: &[Block],
        span: &Span,
        num: Option<&str>,
    ) {
        let open_end = self.src[span.start..span.end].find('\n').map_or(span.end, |q| span.start + q);
        // The closing `@end(callout)` line, with the newline before it.
        let close_start = self.src[span.start..span.end]
            .rfind('\n')
            .map(|p| span.start + p)
            .filter(|&p| p >= open_end && self.src[p + 1..span.end] == *"@end(callout)")
            .unwrap_or(span.end);
        let name = escape(num.unwrap_or(crate::locale::container_name(kind)));
        let _ = write!(
            self.out,
            "<span class=\"chead{}\" data-name=\"{name}\">",
            if title.is_none() { " untitled" } else { "" }
        );
        // The opener's lines (its arguments may take several), and the
        // blank lines after them, are syntax; then comes the title's line.
        let head_end = match title {
            Some(title) => {
                self.gap(span.start..title.span.start, Gap::MarkerLines);
                self.inlines(&title.content, title.span.clone(), Gap::Marker);
                title.span.end
            }
            None => {
                // To the line break before the first block's line.
                let first = blocks.first().map_or(close_start, |b| b.span.start).max(open_end);
                let end = self.src[open_end..first].rfind('\n').map_or(open_end, |n| open_end + n);
                self.gap(span.start..end, Gap::MarkerLines);
                end
            }
        };
        self.out.push_str("</span>");
        let body_end = blocks.last().map_or(head_end, |b| b.span.end).max(head_end).min(close_start);
        self.blocks(blocks, head_end..body_end, Gap::Plain);
        self.gap(body_end..close_start, Gap::Plain);
        self.gap(close_start..span.end, Gap::MarkerLines);
    }

    /// The figure `f` numbered `num`: away from the caret, its `image`
    /// drawn, if there is one; at it, or with no image to show, its source.
    fn figure(&mut self, f: &Figure, span: &Span, num: Option<&str>, image: Option<Image>) {
        if let Some(image) = image {
            self.widget_open("span", "img", span, "");
            let style = figure_style(f, image.size, self.res.em());
            let style = if style.is_empty() { style } else { format!(" style=\"{style}\"") };
            let alt = f.caption.as_ref().map(Caption::plain_text).unwrap_or_default();
            let _ = write!(self.out, "<img src=\"{}\" alt=\"{}\"{style}>", escape(&image.src), escape(&alt));
            self.figure_caption(f.caption.as_ref(), num, None);
            self.out.push_str("</span>");
            return;
        }
        // Away from the caret, one that failed to load says why.
        match (!self.active(span)).then(|| self.res.error_at(span)).flatten() {
            Some(error) => {
                let _ = write!(self.out, "<span class=\"i imgsrc image-error\" title=\"{}\">", escape(&error));
            }
            None => {
                let _ = write!(self.out, "<span class=\"i imgsrc{}\">", self.on(span));
            }
        }
        self.run(span.clone(), "");
        self.out.push_str("</span>");
    }

    /// A chart or plot: drawn, as the PDF draws it, with its caption under
    /// it; or its source, saying, away from the caret, what is wrong with
    /// it.
    fn chart(&mut self, caption: Option<&Caption>, span: &Span, num: Option<&str>, svg: Option<String>) {
        if let Some(svg) = svg {
            self.widget_open("span", "chart", span, "");
            self.out.push_str(&svg);
            self.figure_caption(caption, num, None);
            self.out.push_str("</span>");
            return;
        }
        self.undrawn(span);
    }

    /// The source of what isn't drawn at `span`, saying, away from the
    /// caret, what is wrong with it.
    fn undrawn(&mut self, span: &Span) {
        match (!self.active(span)).then(|| self.res.error_at(span)).flatten() {
            Some(error) => {
                let _ = write!(self.out, "<span class=\"chart-error\" title=\"{}\">", escape(&error));
                self.run(span.clone(), "src");
                self.out.push_str("</span>");
            }
            None => self.run(span.clone(), "src"),
        }
    }

    /// Under a drawn figure or chart, or above a table, as the PDF sets it:
    /// its number, then its caption, markup kept. A widget standing for `at`,
    /// if it is in none.
    fn figure_caption(&mut self, caption: Option<&Caption>, num: Option<&str>, at: Option<&Span>) {
        if caption.is_none() && num.is_none() {
            return;
        }
        let after = if caption.is_some() && num.is_some() { ": " } else { "" };
        match at {
            Some(at) => self.widget_open("span", "caption", at, ""),
            None => self.out.push_str("<span class=\"caption\">"),
        }
        let _ = write!(self.out, "{}{after}", num.map(escape).unwrap_or_default());
        match caption {
            Some(Caption::Text { text, .. }) => self.out.push_str(&escape(text)),
            Some(Caption::Format { inlines, .. }) => self.caption_text(inlines),
            None => {}
        }
        self.out.push_str("</span>");
    }

    /// A caption's Rin text.
    fn caption_text(&mut self, inlines: &[Inline]) {
        if let (Some(first), Some(last)) = (inlines.first(), inlines.last()) {
            self.inlines(inlines, first.span.start..last.span.end, Gap::Marker);
        }
    }

    /// A table with rows of its own, its cells to be edited where they are.
    fn table(&mut self, t: &Table, grid: &Grid, span: &Span, num: Option<&str>) {
        let (start, end) = (self.rel(span.start), self.rel(span.end));
        let _ = write!(self.out, "<span class=\"w table cells\" data-ts=\"{start}\" data-te=\"{end}\">");
        let at = crate::table_edit::captioned(span, t);
        self.figure_caption(t.caption.as_ref(), num, Some(&at));
        self.out.push_str("<span class=\"scroll\"><table>");
        for (section, tag, rows) in [("thead", "th", 0..grid.headers), ("tbody", "td", grid.headers..grid.rows.len())] {
            if !rows.is_empty() {
                let _ = write!(self.out, "<{section}>");
                rows.for_each(|row| self.table_row(tag, row, &grid.rows[row], &t.aligns));
                let _ = write!(self.out, "</{section}>");
            }
        }
        self.out.push_str("</table></span>");
        self.omitted(grid);
        self.out.push_str("</span>");
    }

    fn table_row(&mut self, tag: &str, number: usize, row: &GridRow, aligns: &[Align]) {
        self.out.push_str("<tr>");
        for (column, (cell, align)) in row.cells.iter().zip(aligns).enumerate() {
            let CellPlace::Own { columns, rows } = cell.place else { continue };
            let mut attrs = format!(" data-cell=\"{number},{column}\"");
            let written = crate::table_edit::written(row, column);
            if !written {
                // It stands for what follows the row's last cell.
                let at = crate::table_edit::missing(row, column);
                let (start, end) = (self.rel(at.start), self.rel(at.end));
                let _ = write!(attrs, " contenteditable=\"false\" data-ws=\"{start}\" data-we=\"{end}\"");
            }
            open_cell(&mut self.out, tag, (columns, rows), *align, &plain_text(&cell.content), &attrs);
            if written {
                self.cell(cell);
            }
            let _ = write!(self.out, "</{tag}>");
        }
        self.out.push_str("</tr>");
    }

    /// The text of `cell`; with the caret in the spaces after it, those up
    /// to there.
    fn cell(&mut self, cell: &Cell) {
        let Span { start, end } = cell.span;
        if start == end {
            let _ = write!(self.out, "<span data-o=\"{}\"></span><br>", self.rel(start));
            return;
        }
        self.in_cell = true;
        self.inlines(&cell.content, start..end, Gap::Marker);
        let caret = [self.sel.start, self.sel.end].into_iter().filter(|p| end < *p && *p <= cell.extent.end).max();
        self.run(end..caret.unwrap_or(end), "sp");
        self.in_cell = false;
    }

    /// Under a table, how much of its body isn't drawn, if any: it stands
    /// for the first.
    fn omitted(&mut self, grid: &Grid) {
        let Some(first) = grid.omitted.first() else { return };
        let in_a_row = |o: &Span| {
            let next = grid.rows.partition_point(|r| r.span.start <= o.start);
            next.checked_sub(1).is_some_and(|r| o.start < grid.rows[r].span.end)
        };
        let cells = grid.omitted.iter().filter(|o| in_a_row(o)).count();
        let lines = grid.omitted.len() - cells;
        let mut what = Vec::new();
        match cells {
            0 => {}
            1 => what.push("1 extra cell".to_owned()),
            n => what.push(format!("{n} extra cells")),
        }
        match lines {
            0 => {}
            1 => what.push("1 line that isn't a row".to_owned()),
            n => what.push(format!("{n} lines that aren't rows")),
        }
        self.widget_open("span", "omitted", first, "");
        let _ = write!(self.out, "Not shown: {}</span>", what.join(", "));
    }

    /// Renders `inlines` across `span`; text between them is `gap`.
    fn inlines(&mut self, inlines: &[Inline], span: Span, gap: Gap) {
        let mut pos = span.start;
        for i in inlines {
            self.gap(pos..i.span.start, gap);
            self.inline(i);
            pos = i.span.end;
        }
        self.gap(pos..span.end, gap);
    }

    fn element(&mut self, open: &str, class: &str, i: &Inline, extra: &str) {
        let sep = if class.is_empty() { "" } else { " " };
        let _ = write!(self.out, "<{open} class=\"i{sep}{class}{}\"{extra}>", self.on(&i.span));
        self.inlines(i.children(), i.span.clone(), Gap::Marker);
        let _ = write!(self.out, "</{open}>");
    }

    fn inline(&mut self, i: &Inline) {
        let span = i.span.clone();
        match &i.kind {
            InlineKind::Text(_) | InlineKind::SoftBreak => self.run(span, ""),
            InlineKind::Escape(_) if self.in_cell => {
                let text = escape(&self.src[span.start + 1..span.end]);
                let _ = write!(self.out, "<span data-e data-o=\"{}\">{text}</span>", self.rel(span.start + 1));
            }
            InlineKind::Escape(_) => {
                let _ = write!(self.out, "<span class=\"i esc{}\">", self.on(&span));
                self.run(span.start..span.start + 1, "mk");
                self.run(span.start + 1..span.end, "");
                self.out.push_str("</span>");
            }
            InlineKind::HardBreak => {
                let _ = write!(self.out, "<span class=\"i hb{}\">", self.on(&span));
                self.run(span.start..span.end - 1, "mk");
                self.run(span.end - 1..span.end, "");
                self.out.push_str("</span>");
            }
            InlineKind::Code { content, .. } => {
                let _ = write!(self.out, "<code class=\"i{}\" spellcheck=\"false\">", self.on(&span));
                self.run(span.start..content.start, "mk");
                self.run(content.clone(), "");
                self.run(content.end..span.end, "mk");
                self.out.push_str("</code>");
            }
            InlineKind::Math { math, content, formula } => {
                let svg = (!self.active(&span)).then(|| self.res.math_svg(math, formula, false)).flatten();
                if let Some(svg) = svg {
                    self.widget_open("span", "math", &span, "");
                    self.out.push_str(&svg);
                    self.out.push_str("</span>");
                } else if let Some(error) = (!self.active(&span)).then(|| self.res.error_at(&span)).flatten() {
                    let _ = write!(
                        self.out,
                        "<span class=\"i mathsrc math-error\" title=\"{}\" spellcheck=\"false\">",
                        escape(&error)
                    );
                    self.run(span.start..content.start, "mk");
                    self.run(content.clone(), "");
                    self.run(content.end..span.end, "mk");
                    self.out.push_str("</span>");
                } else {
                    let _ = write!(self.out, "<span class=\"i mathsrc{}\" spellcheck=\"false\">", self.on(&span));
                    self.run(span.start..content.start, "mk");
                    self.run(content.clone(), "");
                    self.run(content.end..span.end, "mk");
                    self.out.push_str("</span>");
                }
            }
            InlineKind::Emph(_) => self.element("em", "", i, ""),
            InlineKind::Strong(_) => self.element("strong", "", i, ""),
            InlineKind::Strike(_) => self.element("s", "", i, ""),
            InlineKind::Highlight(_) => self.element("mark", "", i, ""),
            InlineKind::Sub(_) => self.element("sub", "", i, ""),
            InlineKind::Sup(_) => self.element("sup", "", i, ""),
            InlineKind::Color { color, background, .. } => {
                self.element("span", "color", i, &format!(" style=\"{}\"", color_style(*color, *background)));
            }
            InlineKind::Link { url, title, .. } => {
                let missing = url.strip_prefix('#').is_some_and(|a| !self.res.has_anchor(a));
                let (class, title) = if missing {
                    ("link missing", self.error_title(&span))
                } else {
                    // Its own title, as a browser shows it.
                    ("link", title.as_ref().map(|t| format!(" title=\"{}\"", escape(t))).unwrap_or_default())
                };
                let extra = format!(" data-href=\"{}\"{title}", escape(url));
                self.element("span", class, i, &extra);
            }
            // As written until the sources are set in a style; one with an
            // error is marked.
            InlineKind::Cite(_) => match self.res.error_at(&span) {
                Some(_) => {
                    let _ = write!(
                        self.out,
                        "<span class=\"i cite missing{}\"{}>",
                        self.on(&span),
                        self.error_title(&span)
                    );
                    self.run(span, "");
                    self.out.push_str("</span>");
                }
                // Away from the caret the source hides and the reading shows.
                None => match self.res.citation(span.start) {
                    Some(read) => {
                        let _ = write!(
                            self.out,
                            "<span class=\"i cite{}\" data-ref=\"{}\">",
                            self.on(&span),
                            escape(&read)
                        );
                        self.run(span, "mk");
                        self.out.push_str("</span>");
                    }
                    None => self.run(span, "cite"),
                },
            },
            InlineKind::Ref(label) => match self.res.reference(label) {
                RefTarget::Unknown => self.run(span, "ref"),
                RefTarget::Missing => {
                    let _ =
                        write!(self.out, "<span class=\"i ref missing{}\"{}>", self.on(&span), self.error_title(&span));
                    self.run(span, "");
                    self.out.push_str("</span>");
                }
                // Away from the caret the source hides and the text shows.
                RefTarget::Text(text) => {
                    let _ = write!(self.out, "<span class=\"i ref{}\" data-ref=\"{}\">", self.on(&span), escape(&text));
                    self.run(span, "mk");
                    self.out.push_str("</span>");
                }
            },
            // Away from the caret it reads as its number, its text on hover.
            InlineKind::FootnoteRef(id) => match self.res.footnote(id) {
                NoteTarget::Missing => {
                    let _ = write!(
                        self.out,
                        "<span class=\"i fnref missing{}\"{}>",
                        self.on(&span),
                        self.error_title(&span)
                    );
                    self.run(span, "");
                    self.out.push_str("</span>");
                }
                NoteTarget::Note(n, text) => {
                    let _ = write!(
                        self.out,
                        "<span class=\"i fnref{}\" data-ref=\"{n}\" title=\"{}\">",
                        self.on(&span),
                        escape(&text)
                    );
                    self.run(span, "mk");
                    self.out.push_str("</span>");
                }
                NoteTarget::Unknown => self.run(span, "fnref"),
            },
        }
    }
}

/// The CSS of text in `color`, or with it behind (`background`): an opaque
/// background brings its own text color, to read on it in either theme.
/// Under a figure's or a chart's source, its number, then its caption, as
/// plain text: the attribute that shows them.
fn source_caption(caption: &Option<Caption>, num: Option<&str>) -> String {
    let caption = caption.as_ref().map(|c| c.plain_text().trim().to_owned()).filter(|c| !c.is_empty());
    match (num, caption.as_deref()) {
        (Some(n), Some(c)) => format!(" data-cap=\"{}: {}\"", escape(n), escape(c)),
        (Some(only), None) | (None, Some(only)) => format!(" data-cap=\"{}\"", escape(only)),
        (None, None) => String::new(),
    }
}

fn color_style(color: rinc::color::Color, background: bool) -> String {
    if background {
        let text = crate::color::text_on(color).map_or(String::new(), |c| format!(";color:{c}"));
        format!("background-color:{}{text}", crate::color::to_hex(color))
    } else {
        format!("color:{}", crate::color::to_hex(color))
    }
}

/// The CSS that sizes figure `f`'s image, of `size` pixels if known, as
/// the PDF does, `em` the PDF's: one length given keeps its shape, both
/// set its box, `%` is of the column. The style sheet makes it no wider
/// than the column, smaller as a whole, and the figure the container
/// `cqw` measures.
fn figure_style(f: &Figure, size: Option<(u32, u32)>, em: f32) -> String {
    use rinpdf::doc::Length::{self, Percent, Points};
    let length = |s: &Option<Size>| s.as_ref().and_then(|s| crate::pdf::length(&s.value, em));
    let css = |l: Length| match l {
        Points(p) => format!("{p}pt"),
        Percent(p) => format!("{p}cqw"),
    };
    match (length(&f.width), length(&f.height)) {
        (Some(w), Some(h)) => match (w, h) {
            // Of one unit, its shape is known, and kept as it is made smaller.
            (Points(a), Points(b)) | (Percent(a), Percent(b)) => format!("width:{};aspect-ratio:{}", css(w), a / b),
            _ => format!("width:{};height:{}", css(w), css(h)),
        },
        (Some(w), None) => format!("width:{}", css(w)),
        (None, Some(h)) => match size {
            // As wide as its shape makes it at that height.
            Some((pw, ph)) => {
                let r = pw as f32 / ph as f32;
                let w = match h {
                    Points(p) => Points(p * r),
                    Percent(p) => Percent(p * r),
                };
                format!("width:{}", css(w))
            }
            None => format!("height:{}", css(h)),
        },
        (None, None) => String::new(),
    }
}

/// Keeps only characters safe in a class name.
fn attr_token(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect()
}

/// Escapes text for HTML content and attribute values.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

/// The kind a callout is shown as: a note, when it names no kind (an
/// error).
pub(crate) fn shown_kind(kind: Option<ContainerKind>) -> ContainerKind {
    kind.unwrap_or(ContainerKind::Note)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interact::{Effect, Gesture, GestureKind, dispatch, targets_at};
    use crate::session::{Session, SessionId};

    fn unescape(s: &str) -> String {
        s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&amp;", "&")
    }

    /// (offset, text) of each run.
    type Runs = Vec<(usize, String)>;
    /// (start, end) of each widget.
    type Widgets = Vec<(usize, usize)>;

    /// Extracts runs and widgets, skipping widget contents.
    fn runs(html: &str) -> (Runs, Widgets) {
        let mut runs = Vec::new();
        let mut widgets = Vec::new();
        let mut rest = html;
        while let Some(p) = rest.find('<') {
            rest = &rest[p..];
            let end = rest.find('>').unwrap();
            let tag = &rest[..=end];
            if tag.contains("data-ws=\"") {
                let ws = num_attr(tag, "data-ws");
                let we = num_attr(tag, "data-we");
                widgets.push((ws, we));
                rest = &rest[end + 1..];
                // Skip to the matching close of the widget span.
                let mut depth = 1;
                while depth > 0 {
                    let q = rest.find('<').unwrap();
                    rest = &rest[q..];
                    let e = rest.find('>').unwrap();
                    let t = &rest[..=e];
                    if t.starts_with("</span") {
                        depth -= 1;
                    } else if t.starts_with("<span") {
                        depth += 1;
                    }
                    rest = &rest[e + 1..];
                }
                continue;
            }
            if tag.contains("data-o=\"") {
                let o = num_attr(tag, "data-o");
                let after = &rest[end + 1..];
                let close = after.find("</span>").unwrap();
                runs.push((o, unescape(&after[..close])));
            }
            rest = &rest[end + 1..];
        }
        (runs, widgets)
    }

    fn num_attr(tag: &str, name: &str) -> usize {
        let p = tag.find(&format!("{name}=\"")).unwrap() + name.len() + 2;
        tag[p..].split('"').next().unwrap().parse().unwrap()
    }

    /// Which bytes of `src` a drawn table leaves out: its syntax, the
    /// spaces around its cells' text, and the `\\` of an escape.
    fn left_out(src: &str, doc: &Document) -> Vec<bool> {
        let mut out = vec![false; src.len()];
        each_block(&doc.blocks, &mut |b| {
            let BlockKind::Table(Table { content: TableContent::Rows(grid), .. }) = &b.kind else { return };
            if grid.rows.is_empty() {
                return;
            }
            out[b.span.clone()].fill(true);
            for cell in grid.cells().filter(|c| matches!(c.place, CellPlace::Own { .. })) {
                out[cell.span.clone()].fill(false);
                let mut inlines: Vec<&Inline> = cell.content.iter().collect();
                while let Some(i) = inlines.pop() {
                    if matches!(i.kind, InlineKind::Escape(_)) {
                        out[i.span.start] = true;
                    }
                    inlines.extend(i.children());
                }
            }
        });
        out
    }

    /// Checks that runs and widgets tile every view block exactly, but for
    /// what a drawn table leaves out.
    fn assert_tiles(src: &str, sel: Range<usize>, res: &dyn Resources) {
        let analysis = rinc::analyze(src);
        let doc = analysis.document();
        let left_out = left_out(src, doc);
        let view = render(src, doc, sel.clone(), res);
        let mut covered = vec![0u8; src.len()];
        for vb in &view {
            let (runs, widgets) = runs(&vb.html);
            let mut pieces: Vec<(usize, usize)> =
                runs.iter().map(|(o, t)| (vb.span.start + o, vb.span.start + o + t.len())).collect();
            for (o, t) in &runs {
                let s = vb.span.start + o;
                let text = &src[s..s + t.len()];
                assert!(text == t || text.replace('\n', " ") == *t, "run text mismatch in {:?}", vb.html);
            }
            pieces.extend(widgets.iter().map(|(s, e)| (vb.span.start + s, vb.span.start + e)));
            pieces.sort();
            let mut pos = vb.span.start;
            for (s, e) in pieces.into_iter().chain([(vb.span.end, vb.span.end)]) {
                assert!(s >= pos, "overlap at {pos} in {:?} (sel {sel:?})\n{}", src, vb.html);
                assert!(left_out[pos..s].iter().all(|l| *l), "gap at {pos} in {:?} (sel {sel:?})\n{}", src, vb.html);
                pos = e;
            }
            for b in vb.span.clone() {
                covered[b] += 1;
            }
        }
        // Every byte is in exactly one view block, except newlines between blocks.
        for (i, c) in covered.iter().enumerate() {
            assert!(*c <= 1, "byte {i} rendered twice in {src:?}");
            if *c == 0 {
                assert_eq!(src.as_bytes()[i], b'\n', "byte {i} of {src:?} not rendered");
            }
        }
    }

    const SAMPLE: &str = "---\ntitle: T\n---\n# Head {#h}\n\nText *em* **st** ~~s~~ ==m== H~2~O x^2^ `c` $x^2$ {red}r{/} [l](u) @h [^1] \\* end  \nbreak\n\n@img(\"i.png\", caption=\"a\", width=\"50%\")\n\n\n> quote\n> more\n\n- a\n  - b\n- [x] t\n\n1. one\n\n@table(caption=\"cap\", align=[left, right])\n@header(a; b)\n@row(1; <)\n@end(table)\n\n@callout(note)\n@title(Title)\nInside\n\nTwo\n@end(callout)\n\n@callout(proof)\nP\n@end(callout)\n\n@code(rs)\ncode\n@end(code)\n\n@math() {#eq}\ny\n@end(math)\n\n---\n\n[^1]: Foot\n";

    /// Draws what `All` draws, with nothing wrong anywhere.
    struct Drawn;
    impl Resources for Drawn {
        fn math_svg(&self, math: &str, parsed: &rinc::math::Parsed, display: bool) -> Option<String> {
            All.math_svg(math, parsed, display)
        }
        fn image(&self, path: &str) -> Option<Image> {
            All.image(path)
        }
    }

    struct All;
    impl Resources for All {
        fn error_at(&self, span: &Range<usize>) -> Option<String> {
            Some(format!("wrong at {}", span.start))
        }
        fn has_anchor(&self, anchor: &str) -> bool {
            anchor == "plan"
        }
        fn math_svg(&self, _: &str, _: &rinc::math::Parsed, _: bool) -> Option<String> {
            Some("<svg></svg>".into())
        }
        fn image(&self, path: &str) -> Option<Image> {
            // A PNG twice as wide as high; the size of others unknown.
            Some(Image { src: format!("asset://{path}"), size: path.ends_with(".png").then_some((2, 1)) })
        }
        fn number(&self, start: usize) -> Option<String> {
            Some(format!("N{start}"))
        }
        fn footnote(&self, id: &str) -> NoteTarget {
            match id {
                "1" => NoteTarget::Note(1, "Foot & \"more\"".into()),
                "gone" => NoteTarget::Missing,
                _ => NoteTarget::Unknown,
            }
        }
        fn reference(&self, label: &str) -> RefTarget {
            match label {
                "h" => RefTarget::Text("Section 1".into()),
                l if l.starts_with("tbl") => RefTarget::Text(format!("Table <{l}>")),
                _ => RefTarget::Missing,
            }
        }
    }

    #[test]
    fn backgrounds_bring_a_readable_text_color() {
        let html = |src: &str| {
            render(src, rinc::analyze(src).document(), 0..0, &NoResources)
                .into_iter()
                .map(|v| v.html)
                .collect::<String>()
        };
        assert!(html("a {bg:#d4f7d4}b{/}").contains("background-color:#d4f7d4;color:#1f2328\""));
        assert!(html("a {bg:navy}b{/}").contains("background-color:#000080;color:#f6f8fa\""));
        assert!(html("a {bg:#ffff0033}b{/}").contains("background-color:#ffff0033\""));
    }

    #[test]
    fn code_and_math_are_not_spell_checked() {
        let src = "Prose `code` and $x$.\n\n@code()\nfn\n@end(code)\n\n@math()\ny\n@end(math)\n\nMore prose.";
        let view = render(src, rinc::analyze(src).document(), src.len()..src.len(), &NoResources);
        let off = |text: &str| {
            let b = view.iter().find(|b| b.html.contains(text)).unwrap();
            b.html.matches("spellcheck=\"false\"").count()
        };
        assert_eq!((off("Prose"), off("fn"), off("\ny\n"), off("More")), (2, 1, 1, 0));
    }

    #[test]
    fn failed_formulas_say_why() {
        struct Broken;
        impl Resources for Broken {
            fn error_at(&self, span: &Range<usize>) -> Option<String> {
                Some(format!("bad <{span:?}>"))
            }
        }
        let src = "See $\\alpha$ here.\n\n@math()\n\\beta\n@end(math)";
        let html: String = render(src, rinc::analyze(src).document(), src.len()..src.len(), &Broken)
            .into_iter()
            .map(|b| b.html)
            .collect();
        assert!(html.contains("class=\"i mathsrc math-error\" title=\"bad &lt;4..12&gt;\""), "{html}");
        // The block holding the caret is being edited: no complaint yet.
        assert!(!html.contains("28..33"), "{html}");
        let html: String =
            render(src, rinc::analyze(src).document(), 0..0, &Broken).into_iter().map(|b| b.html).collect();
        assert!(html.contains("<span class=\"math-error\" title=\"bad &lt;28..33&gt;\">"), "the formula's lines");
        assert_tiles(src, 0..0, &Broken);
        // So does an image that failed to load, away from the caret.
        let src = "A\n\n@img(\"gone.png\")\n\nb";
        let html = |sel: Range<usize>| -> String {
            render(src, rinc::analyze(src).document(), sel, &Broken).into_iter().map(|b| b.html).collect()
        };
        let away = html(src.len()..src.len());
        assert!(away.contains("<span class=\"i imgsrc image-error\" title=\"bad &lt;3..19&gt;\">"), "{away}");
        let near = html(5..5);
        assert!(!near.contains("image-error"), "{near}");
    }

    #[test]
    fn code_blocks_are_highlighted() {
        let src = "@code(rust)\nlet x = \"é\"; // hi\n@end(code)";
        let html: String =
            render(src, rinc::analyze(src).document(), 0..0, &NoResources).into_iter().map(|b| b.html).collect();
        assert!(
            html.contains("<span class=\"src lang-rust\"><span class=\"tk-kw\" data-o=\"12\">let</span>"),
            "{html}"
        );
        assert!(html.contains("<span class=\"tk-str\" data-o=\"20\">&quot;é&quot;</span>"), "{html}");
        assert!(html.contains("<span class=\"tk-com\" data-o=\"26\">// hi</span>"), "{html}");
        assert_tiles(src, 0..0, &NoResources);
        assert_tiles(src, 14..14, &NoResources);
    }

    #[test]
    fn code_keeps_its_indentation() {
        let src = "@code()\na\n  b\n@end(code)";
        let html: String =
            render(src, rinc::analyze(src).document(), 0..0, &NoResources).into_iter().map(|b| b.html).collect();
        assert!(html.contains("<span data-o=\"8\">a\n  b</span>"), "{html}");
        for at in [0, 8, 13, src.len()] {
            assert_tiles(src, at..at, &NoResources);
        }
    }

    #[test]
    fn numbered_blocks_carry_their_numbers() {
        let src = "# H\n\n@img(\"f.png\", caption=\"Cap\")\n\n@table(caption=\"T\")\n@header(a)\n@end(table)\n\n@math() {#e}\nx\n@end(math)\n\n@callout(lemma)\nL.\n@end(callout)";
        let view = render(src, rinc::analyze(src).document(), 0..0, &All);
        let html: String = view.iter().map(|b| b.html.as_str()).collect();
        assert!(html.contains("<div class=\"b h h1 on\" data-num=\"N0\">"), "{html}");
        assert!(html.contains("<span class=\"caption\">N5: Cap</span>"), "{html}");
        assert!(html.contains(">N35: T</span><span class=\"scroll\"><table>"), "{html}");
        let at = |t: &str| src.find(t).unwrap();
        let math = format!("<div class=\"b mathblock\" data-num=\"N{}\" spellcheck=\"false\">", at("@math"));
        assert!(html.contains(&math), "{html}");
        assert!(html.contains(&format!("<span class=\"chead untitled\" data-name=\"N{}\">", at("@callout"))));
    }

    #[test]
    fn figures_are_sized_as_the_pdf_sizes_them() {
        let style = |path: &str, args: &str| {
            let src = format!("@img(\"{path}\"{args})\n\nx");
            let html: String = render(&src, rinc::analyze(src.as_str()).document(), src.len()..src.len(), &All)
                .into_iter()
                .map(|b| b.html)
                .collect();
            let img = &html[html.find("<img ").unwrap_or_else(|| panic!("{html}"))..];
            img.find("style=\"").map(|i| img[i + 7..][..img[i + 7..].find('"').unwrap()].to_owned())
        };
        let png = |args: &str| style("a.png", args);
        // At its own size, made smaller to fit the column, as the CSS has it.
        assert_eq!(png(""), None);
        // One length keeps its shape; `%` is of the column, `em` the PDF's.
        assert_eq!(png(", width=\"50%\"").as_deref(), Some("width:50cqw"));
        assert_eq!(png(", width=\"2em\"").as_deref(), Some("width:22pt"));
        assert_eq!(png(", height=\"1in\"").as_deref(), Some("width:144pt"));
        assert_eq!(png(", height=\"50%\"").as_deref(), Some("width:100cqw"));
        // Both set its box, made smaller as a whole.
        assert_eq!(png(", width=\"1in\", height=\"2in\"").as_deref(), Some("width:72pt;aspect-ratio:0.5"));
        assert_eq!(png(", width=\"50%\", height=\"25%\"").as_deref(), Some("width:50cqw;aspect-ratio:2"));
        assert_eq!(png(", width=\"50%\", height=\"1in\"").as_deref(), Some("width:50cqw;height:72pt"));
        // Its height alone, of an image of no known size.
        assert_eq!(style("a.svg", ", height=\"1in\"").as_deref(), Some("height:72pt"));
        // No size: none the PDF reads.
        assert_eq!(png(", width=\"96\", height=\"x\""), None);
    }

    #[test]
    fn figures_show_their_number_with_or_without_a_caption() {
        let html = |src: &str, res: &dyn Resources| -> String {
            render(src, rinc::analyze(src).document(), 0..0, res).into_iter().map(|b| b.html).collect()
        };
        // Under the image drawn: its number, then its caption, markup kept.
        let src = "x\n\n@img(\"f.png\")";
        assert!(html(src, &All).contains("<div class=\"b figure\"><span class=\"w img\""), "{}", html(src, &All));
        assert!(html(src, &All).contains("alt=\"\"><span class=\"caption\">N3</span></span>"));
        let src = "x\n\n@img(\"f.png\", caption=@format(a *b* <c>))";
        let away = html(src, &All);
        let drawn = "alt=\"a b &lt;c&gt;\"><span class=\"caption\">N3: <span data-o=\"30\">a </span>\
                     <em class=\"i\"><span class=\"mk\" data-o=\"32\">*</span><span data-o=\"33\">b</span>\
                     <span class=\"mk\" data-o=\"34\">*</span></em><span data-o=\"35\"> &lt;c&gt;</span></span>";
        assert!(away.contains(drawn), "{away}");
        let src = "x\n\n@img(\"f.png\", caption=\"a *b*\")";
        assert!(html(src, &All).contains("<span class=\"caption\">N3: a *b*</span>"), "a string is taken as written");
        // Its colors, as the PDF sets them.
        let src = "x\n\n@img(\"f.png\", caption=@format(a b {red}c{/}))";
        let away = html(src, &All);
        assert!(away.contains("<span class=\"i color\" style=\"color:#"), "{away}");
        // With no image drawn, under its source, as plain text; unnumbered,
        // as the PDF sets it, its caption alone.
        let src = "x\n\n@img(\"f.png\", caption=@format(a *b*))";
        assert!(
            html(src, &NoResources).contains("<div class=\"b figure\" data-cap=\"a b\">"),
            "{}",
            html(src, &NoResources)
        );
        // One of a citation alone has no plain text: its number alone.
        struct Numbered;
        impl Resources for Numbered {
            fn number(&self, _: usize) -> Option<String> {
                Some("Figure 1".into())
            }
        }
        let away = html("x\n\n@img(\"f.png\", caption=@format(@cite(a)))", &Numbered);
        assert!(away.contains(" data-cap=\"Figure 1\">"), "{away}");
    }

    #[test]
    fn a_drawn_caption_shows_what_it_refers_to() {
        struct Drawn;
        impl Resources for Drawn {
            fn image(&self, path: &str) -> Option<Image> {
                All.image(path)
            }
            fn chart(&self, _: &str, _: Option<&str>) -> Option<String> {
                Some("<svg>drawn</svg>".into())
            }
            fn math_svg(&self, math: &str, parsed: &rinc::math::Parsed, display: bool) -> Option<String> {
                All.math_svg(math, parsed, display)
            }
            fn reference(&self, label: &str) -> RefTarget {
                All.reference(label)
            }
            fn footnote(&self, id: &str) -> NoteTarget {
                All.footnote(id)
            }
            fn citation(&self, _: usize) -> Option<String> {
                Some("[1]".into())
            }
        }
        let caption = "caption=@format($x$, @ref(h) @cite(a)[^1] @ref(none))";
        for block in [
            format!("@img(\"f.png\", {caption})"),
            format!("@chart(\"s.csv\", x=\"m\", {caption})\n@bar(\"v\")\n@end(chart)"),
            format!("@plot(xmin=0, xmax=1, {caption})\nf(x) = x\n@end(plot)"),
        ] {
            let src = format!("{block}\n\nEnd");
            let html = &render(&src, rinc::analyze(src.as_str()).document(), src.len()..src.len(), &Drawn)[0].html;
            let caption = &html[html.find("<span class=\"caption\">").expect("it has a caption")..];
            for shown in [
                "<svg></svg>",
                "<span class=\"i ref\" data-ref=\"Section 1\">",
                "<span class=\"i cite\" data-ref=\"[1]\">",
                "<span class=\"i fnref\" data-ref=\"1\"",
                "<span class=\"i ref missing\">",
            ] {
                assert!(caption.contains(shown), "{shown}: {html}");
            }
        }
    }

    #[test]
    fn links_to_no_heading_are_marked() {
        let src = "[a](#plan) [b](#gone) [c](https://x.org/#gone)";
        let html = &render(src, rinc::analyze(src).document(), 0..0, &All)[0].html;
        assert!(html.contains("<span class=\"i link on\" data-href=\"#plan\">"), "{html}");
        assert!(html.contains("<span class=\"i link missing\" data-href=\"#gone\" title=\"wrong at 11\">"), "{html}");
        assert!(html.contains("<span class=\"i link\" data-href=\"https://x.org/#gone\">"), "{html}");
    }

    #[test]
    fn footnote_references_read_as_their_number() {
        let src = "A[^1] b[^none][^gone].\n\n[^1]: Foot\n";
        let away = render(src, rinc::analyze(src).document(), src.len()..src.len(), &All);
        assert!(
            away[0].html.contains(
                "<span class=\"i fnref\" data-ref=\"1\" title=\"Foot &amp; &quot;more&quot;\"><span class=\"mk\" data-o=\"1\">[^1]</span></span>"
            ),
            "{}",
            away[0].html
        );
        assert!(
            away[2].html.contains(
                "<span class=\"i fnlabel\" data-ref=\"1.\"><span class=\"mk\" data-o=\"0\">[^1]: </span></span>"
            ),
            "{}",
            away[2].html
        );
        // Unresolved it stays as written; with no definition, it says so.
        assert!(away[0].html.contains("<span class=\"fnref\" data-o=\"7\">[^none]</span>"), "{}", away[0].html);
        assert!(
            away[0].html.contains(
                "<span class=\"i fnref missing\" title=\"wrong at 14\"><span data-o=\"14\">[^gone]</span></span>"
            ),
            "{}",
            away[0].html
        );
        let near = render(src, rinc::analyze(src).document(), 2..2, &All);
        assert!(near[0].html.contains("<span class=\"i fnref on\" data-ref=\"1\""), "{}", near[0].html);
    }

    #[test]
    fn citations_read_as_the_style_writes_them() {
        struct Cited(crate::cite::Bibliography);
        impl Resources for Cited {
            fn citation(&self, start: usize) -> Option<String> {
                self.0.citations.get(&start).cloned()
            }
            fn entries(&self) -> &[crate::cite::Entry] {
                &self.0.entries
            }
        }
        let src = "@source(a, type=book, title=@format(*A* & B))\n\nSee @cite(a).\n\n@references()";
        let analysis = rinc::analyze(src);
        let doc = analysis.document();
        let res = Cited(crate::cite::bibliography(&analysis));
        let html = |sel: Range<usize>| render(src, doc, sel, &res).into_iter().map(|v| v.html).collect::<String>();
        let away = html(0..0);
        assert!(
            away.contains("<span class=\"i cite\" data-ref=\"[1]\"><span class=\"mk\" data-o=\"4\">@cite(a)</span>"),
            "{away}"
        );
        assert!(
            away.contains("<span class=\"entry\"><span class=\"label\">[1]</span> <em><em>A</em> &amp; B</em>.</span>"),
            "{away}"
        );
        assert!(!html(src.len()..src.len()).contains("biblio"), "at the caret, the source");
        assert_tiles(src, 0..0, &res);
    }

    #[test]
    fn references_show_what_they_point_to() {
        let src = "see @ref(tbl-a) and @ref(nope).";
        let away = render(src, rinc::analyze(src).document(), src.len()..src.len(), &All);
        assert!(away[0].html.contains(
            "<span class=\"i ref\" data-ref=\"Table &lt;tbl-a&gt;\"><span class=\"mk\" data-o=\"4\">@ref(tbl-a)</span></span>"
        ));
        assert!(away[0].html.contains(
            "<span class=\"i ref missing\" title=\"wrong at 20\"><span data-o=\"20\">@ref(nope)</span></span>"
        ));
        let near = render(src, rinc::analyze(src).document(), 5..5, &All);
        assert!(near[0].html.contains("<span class=\"i ref on\" data-ref="));
        let unresolved = render(src, rinc::analyze(src).document(), 0..0, &NoResources);
        assert!(unresolved[0].html.contains("<span class=\"ref\" data-o=\"4\">@ref(tbl-a)</span>"));
    }

    #[test]
    fn runs_tile_the_source_for_every_caret() {
        let mut positions: Vec<usize> = SAMPLE.char_indices().map(|(i, _)| i).collect();
        positions.push(SAMPLE.len());
        for p in positions {
            assert_tiles(SAMPLE, p..p, &NoResources);
            assert_tiles(SAMPLE, p..p, &All);
        }
        assert_tiles(SAMPLE, 0..SAMPLE.len(), &All);
    }

    #[test]
    fn pieces_depend_on_the_selection_only_through_its_key() {
        let analysis = rinc::analyze(SAMPLE);
        let doc = analysis.document();
        let pieces = layout(SAMPLE, doc);
        let mut positions: Vec<usize> = SAMPLE.char_indices().map(|(i, _)| i).step_by(3).collect();
        positions.push(SAMPLE.len());
        for piece in &pieces {
            let mut seen: std::collections::HashMap<Option<(usize, usize)>, String> = Default::default();
            for &p in &positions {
                let key = selection_key(piece, &(p..p));
                let html = render_piece(SAMPLE, doc, piece, p..p, &All);
                if let Some(prev) = seen.get(&key) {
                    assert_eq!(prev, &html, "piece {:?} at {p}", piece.span);
                } else {
                    seen.insert(key, html);
                }
            }
        }
    }

    #[test]
    fn any_text_tiles_and_callouts_are_callouts() {
        for src in [
            "@callout(details)\n@title(How *to*)\nRun.\n@end(callout)",
            "@callout(tip) {#tip-a}\n\n@title(Better)  \na\n@end(callout)\nafter",
            "@callout(theorem)\n@title(T)\n- a\n  - b\n@end(callout)\n\n@callout(tip)\nopen",
            // Titles left open, out of place, or followed by more.
            "@callout(note)\n@title(*a\nb\n@title(c)\n@end(callout) x",
            "@callout(proof)\n@title(P) q\n@title(R)\n\n@callout(nope\n",
            // An opener over several lines, blank lines after it.
            "@callout(\n  note\n)\n\nBody\n@end(callout)\n@callout(\ntip)\n@end(callout)",
            "> Use *this*.\n>\n> Two.\n\n>",
            "# T {#sec}\n\n- a\n  b\n- [x] c\n\n3. n",
            "@table(align=[left, center], caption=@format(*Cap*)) {#tbl-a}\n@header(a; b)\n@row(`x ; y`;\n  <)\n@end(table)",
            "@table()\n@header(a\n b)\n@row(1; `2)\n@row(3; 4)\nno row\n@end(table)",
            "@code(rust)\nfn a() {\n\n  b\n}\n@end(code)\n\n- i\n\n  @code()\n  code\n  @end(code)",
            "@math() {#eq-a}\nx^2\n@end(math)\n\nSee @ref(eq-a), @nope and $y$.",
            "@source(a, type=book,\n  title=@format(*T*), year=1)\n@source(b\n\nText.",
            "Term\n: Def *one*\n: Two\n  more",
            "[^n]: A note.\n  More.\n\nText[^n] and [^gone].",
            "<https://x.y> and <a@b.co>, {red}c{/} ==m== ~~s~~ H~2~O \\*",
            "[a](b \"t\")\n@img(\"p.png\",\n  width=\"50%\") {#fig}\n\n---\n\n\\newpage",
            "- @img(\"p.png\", caption=@format(*a*))\n\n> @img(\"q.png\"\n\n@img(\"r.png\") {#x",
            // Text that isn't Rin still tiles, as plain text.
            "Title\n=====\n\n<b>x</b> &amp; [TOC] :tada: ^[n]",
        ] {
            let mut positions: Vec<usize> = src.char_indices().map(|(i, _)| i).collect();
            positions.push(src.len());
            for p in positions {
                assert_tiles(src, p..p, &All);
            }
        }
        let src = "@callout(tip)\na\n@end(callout)";
        let view = render(src, rinc::analyze(src).document(), 0..0, &NoResources);
        assert!(view[0].html.contains("callout tip"), "{}", view[0].html);
        // Away from the caret, an opener over several lines is hidden whole.
        let src = "x\n\n@callout(\n  note\n)\n\nBody\n@end(callout)";
        let view = render(src, rinc::analyze(src).document(), 0..0, &NoResources);
        let head = "<span class=\"chead untitled\" data-name=\"Note\"><span class=\"mk\" data-o=\"0\">@callout(\n  note\n)\n</span></span><span data-o=\"19\">\n</span>";
        assert!(view[2].html.contains(head), "{}", view[2].html);
    }

    #[test]
    fn tiles_odd_documents() {
        for src in [
            "",
            "\n",
            "\n\n",
            "a",
            "a\n",
            "\na",
            "# ",
            "- ",
            "> ",
            "@code()",
            "@code(",
            "@math()\n",
            "@callout(note)",
            "@callout(note)\n@title(",
            "|a|\n|-|",
            "a\n\n\n\nb\n\n",
        ] {
            assert_tiles(src, 0..0, &All);
            assert_tiles(src, src.len()..src.len(), &All);
        }
    }

    #[test]
    fn blank_lines_get_their_own_blocks() {
        let view = render("a\n\n\nb\n", rinc::analyze("a\n\n\nb\n").document(), 0..0, &NoResources);
        let spans: Vec<Span> = view.iter().map(|v| v.span.clone()).collect();
        assert_eq!(spans, vec![0..1, 2..2, 3..3, 4..5, 6..6]);
    }

    #[test]
    fn empty_document_has_one_line() {
        let view = render("", rinc::analyze("").document(), 0..0, &NoResources);
        assert_eq!(view.len(), 1);
        assert_eq!(view[0].span, 0..0);
    }

    #[test]
    fn markers_are_on_only_near_the_caret() {
        let src = "a **b** c";
        let away = render(src, rinc::analyze(src).document(), 0..0, &NoResources);
        assert!(away[0].html.contains("<strong class=\"i\">"));
        let near = render(src, rinc::analyze(src).document(), 3..3, &NoResources);
        assert!(near[0].html.contains("<strong class=\"i on\">"));
    }

    #[test]
    fn widgets_replace_inactive_math_and_images() {
        let src = "x $y$\n@img(\"p.png\")\nz";
        let away = render(src, rinc::analyze(src).document(), src.len()..src.len(), &All);
        assert!(away[0].html.contains("class=\"w math\""));
        assert!(away[1].html.contains("<img src=\"asset://p.png\""), "{}", away[1].html);
        let near = render(src, rinc::analyze(src).document(), 3..3, &All);
        assert!(near[0].html.contains("mathsrc on"));
    }

    #[test]
    fn a_files_table_is_drawn_away_from_the_caret_unless_something_is_wrong() {
        /// Draws every table's rows, and finds `bad.csv`'s wrong.
        struct Drawn(usize, usize);
        impl Resources for Drawn {
            fn chart(&self, source: &str, path: Option<&str>) -> Option<String> {
                Some(format!("<i>{} of {}</i>", source.len(), path.unwrap()))
            }
            fn error_at(&self, span: &Range<usize>) -> Option<String> {
                (span.start == self.0).then(|| "no such column".into())
            }
            fn number(&self, _: usize) -> Option<String> {
                Some("Table 1".into())
            }
            fn open(&self, start: usize) -> bool {
                start == self.1
            }
        }
        let table = "@table(\"a.csv\", caption=@format(A *b*)) {#t}";
        let src = format!("{table}\n\n@table(\"bad.csv\")\n\nEnd");
        let html =
            |open: usize| render(&src, rinc::analyze(src.as_str()).document(), 3..3, &Drawn(table.len() + 2, open));
        let away = html(src.len());
        let caption =
            away[0].html.find("<span class=\"caption\">Table 1: <span").unwrap_or_else(|| panic!("{}", away[0].html));
        let rows = away[0].html.find(&format!("<i>{} of a.csv</i>", table.len())).expect("its rows");
        assert!(away[0].html.contains("class=\"w table cells\"") && caption < rows, "{}", away[0].html);
        assert!(away[2].html.contains("<span class=\"chart-error\" title=\"no such column\">"), "{}", away[2].html);
        assert!(!html(0)[0].html.contains("<i>"), "its source, once opened");
    }

    /// Shows the source of the table starting at 0.
    struct Open;
    impl Resources for Open {
        fn open(&self, start: usize) -> bool {
            start == 0
        }
    }

    /// What each cell of `src`'s tables holds, the selection at `sel`.
    fn cells(src: &str, sel: Range<usize>) -> Vec<String> {
        let view = render(src, rinc::analyze(src).document(), sel, &NoResources);
        let html: String = view.into_iter().map(|b| b.html).collect();
        let html = html.replace("<th ", "<td ").replace("</th>", "</td>");
        let cells = html.split("<td ").skip(1);
        cells.map(|c| c.split_once('>').unwrap().1.split_once("</td>").unwrap().0.to_owned()).collect()
    }

    #[test]
    fn cells_are_runs_and_syntax_is_left_out() {
        let src = "@table()\n@header(a; **b**)\n@row(x\\;y; \\<)\n@end(table)";
        let caret = src.find("(a").unwrap() + 1;
        let html = render(src, rinc::analyze(src).document(), caret..caret, &NoResources)[0].html.clone();
        let table = format!("<span class=\"w table cells\" data-ts=\"0\" data-te=\"{}\">", src.len());
        assert!(html.contains(&table), "{html}");
        assert!(html.contains("data-cell=\"0,1\"") && html.contains("data-cell=\"1,0\""), "{html}");
        assert!(!html.contains("@row") && !html.contains("contenteditable"), "{html}");
        let cells = cells(src, caret..caret);
        assert_eq!(cells[0], format!("<span data-o=\"{caret}\">a</span>"));
        assert!(cells[1].starts_with("<strong class=\"i\"><span class=\"mk\""), "{}", cells[1]);
        let x = src.find('x').unwrap();
        assert_eq!(
            cells[2],
            format!(
                "<span data-o=\"{x}\">x</span><span data-e data-o=\"{}\">;</span><span data-o=\"{}\">y</span>",
                x + 2,
                x + 3
            )
        );
        assert!(cells[3].contains(">&lt;</span>"), "{}", cells[3]);
        for at in 0..=src.len() {
            assert_tiles(src, at..at, &All);
        }
    }

    #[test]
    fn an_empty_cell_has_a_place_for_the_caret() {
        let src = "@table()\n@header(a; )\n@row(;b)\n@end(table)";
        let at = src.find("; )").unwrap() + 1;
        for sel in [0, at, at + 1] {
            assert_eq!(cells(src, sel..sel)[1], format!("<span data-o=\"{at}\"></span><br>"));
        }
    }

    #[test]
    fn a_line_break_in_a_cell_is_a_space() {
        let src = "@table()\n@header(one\n  *two\n  three*)\n@end(table)";
        let cell = &cells(src, 0..0)[0];
        assert!(!cell.contains('\n') && cell.contains(">   </span>"), "{cell}");
        assert_tiles(src, 0..0, &NoResources);
    }

    #[test]
    fn spaces_show_at_the_caret_only() {
        let src = "@table()\n@header(  a  ; b)\n@end(table)";
        let a = src.find("  a").unwrap() + 2;
        assert_eq!(cells(src, a + 1..a + 1)[0], format!("<span data-o=\"{a}\">a</span>"));
        assert_eq!(
            cells(src, a + 2..a + 2)[0],
            format!("<span data-o=\"{a}\">a</span><span class=\"sp\" data-o=\"{}\"> </span>", a + 1)
        );
    }

    #[test]
    fn an_open_table_is_its_source() {
        let src = "@table()\n@header(a)\n@end(table)";
        let html = &render(src, rinc::analyze(src).document(), 0..0, &Open)[0].html;
        assert!(html.contains(&format!("<span class=\"src\" data-o=\"0\">{src}</span>")), "{html}");
        // The one after it isn't.
        let two = format!("{src}\n\n{src}");
        assert!(render(&two, rinc::analyze(two.as_str()).document(), 0..0, &Open)[2].html.contains("<table>"));
    }

    #[test]
    fn a_missing_cell_is_a_widget() {
        let src = "@table()\n@header(a; b)\n@row(1)\n@end(table)";
        let html = &render(src, rinc::analyze(src).document(), 0..0, &NoResources)[0].html;
        let at = src.find("1)").unwrap() + 1;
        let widget = format!("contenteditable=\"false\" data-ws=\"{at}\" data-we=\"{}\"", at + 1);
        assert!(html.contains(&widget), "{html}");
    }

    #[test]
    fn a_tables_number_and_caption_stand_for_where_they_are_written() {
        struct Numbered;
        impl Resources for Numbered {
            fn number(&self, _: usize) -> Option<String> {
                Some("Table 1".into())
            }
        }
        for (args, range) in [("caption=\"C\"", 15..18), ("", 0..7)] {
            let src = format!("@table({args})\n@header(a)\n@end(table)");
            let html = &render(&src, rinc::analyze(src.as_str()).document(), 0..0, &Numbered)[0].html;
            let widget = format!(
                "<span class=\"w caption\" contenteditable=\"false\" data-ws=\"{}\" data-we=\"{}\">Table 1",
                range.start, range.end
            );
            assert!(html.contains(&widget), "{html}");
        }
    }

    #[test]
    fn a_table_without_rows_shows_its_source() {
        for table in
            ["@table(caption=\"x\n\nlots of text\n\nMore", "@table()\n@end(table)", "@table()\nno row\n@end(table)"]
        {
            let src = format!("Intro\n\n{table}");
            let view = render(&src, rinc::analyze(src.as_str()).document(), 0..0, &NoResources);
            let html: String = view.iter().map(|b| b.html.as_str()).collect();
            assert!(!html.contains("<table>"), "{html}");
            let last = table.lines().last().unwrap();
            assert!(html.contains(last), "{last} in {html}");
        }
    }

    #[test]
    fn a_files_cells_are_text_as_it_is() {
        let a = rinc::analyze("@table(\"a.csv\", align=[left, right])");
        let BlockKind::Table(t) = &a.document().blocks[0].kind else { unreachable!() };
        let csv = "a,<b>\n**x**,\"1 & 2\r\n3\"\n,antidisestablishment\n\"y\n\",\"z\n\n\"\n";
        let data = crate::csv::parse(csv.as_bytes()).map_err(crate::csv::Unread::Malformed);
        let html = crate::tables::html(t, t.file().unwrap(), &data).unwrap().html;
        let (left, right) = ("style=\"text-align:left\"", "style=\"text-align:right\"");
        assert_eq!(
            html,
            format!(
                "<span class=\"scroll\"><table><thead><tr><th data-cell=\"0,0\" {left}>a</th><th data-cell=\"0,1\" {right}>&lt;b&gt;</th></tr></thead>\
                 <tbody><tr><td data-cell=\"1,0\" {left}>**x**</td><td data-cell=\"1,1\" {right}>1 &amp; 2<br>3</td></tr>\
                 <tr><td data-cell=\"2,0\" {left}></td><td data-cell=\"2,1\" class=\"long\" {right}>antidisestablishment</td></tr>\
                 <tr><td data-cell=\"3,0\" {left}>y<br><br></td><td data-cell=\"3,1\" {right}>z<br><br><br></td></tr></tbody></table></span>"
            )
        );
    }

    #[test]
    fn charts_are_drawn_away_from_the_caret_unless_something_is_wrong() {
        /// Draws every chart but `gone.csv`'s, and finds `bad.csv`'s wrong.
        struct Drawn(usize);
        impl Resources for Drawn {
            fn chart(&self, source: &str, _: Option<&str>) -> Option<String> {
                (!source.contains("gone")).then(|| "<svg>drawn</svg>".into())
            }
            fn error_at(&self, span: &Range<usize>) -> Option<String> {
                (span.start == self.0).then(|| "can't read the file `bad.csv`".into())
            }
            fn number(&self, _: usize) -> Option<String> {
                Some("Figure 1".into())
            }
        }
        let src = "@chart(\"s.csv\", x=\"m\", caption=\"Sales\")\n@bar(\"v\")\n@end(chart)\n\n\
                   @chart(\"gone.csv\", x=\"m\")\n@bar(\"v\")\n@end(chart)\n\n\
                   @chart(\"bad.csv\", x=\"m\")\n@bar(\"v\")\n@end(chart)\n\nEnd";
        let res = Drawn(src.find("@chart(\"bad").unwrap());
        let html = |sel: Range<usize>| {
            let doc = rinc::analyze(src);
            render(src, doc.document(), sel, &res).into_iter().map(|b| b.html).collect::<Vec<_>>().join("\n")
        };
        let away = html(src.len()..src.len());
        assert_eq!(away.matches("<svg>drawn</svg>").count(), 1, "{away}");
        assert!(away.contains("class=\"w chart\"") && away.contains("<span class=\"caption\">Figure 1: Sales</span>"));
        // One not drawn yet shows its source, its number under it.
        assert!(away.contains("data-cap=\"Figure 1\""), "{away}");
        assert!(away.contains("<span class=\"chart-error\" title=\"can't read the file `bad.csv`\">"), "{away}");
        // With the caret in it, its source.
        assert!(!html(3..3).contains("<svg>drawn</svg>"));
    }

    #[test]
    fn plots_are_drawn_as_charts_are() {
        struct Drawn(usize);
        impl Resources for Drawn {
            fn chart(&self, source: &str, _: Option<&str>) -> Option<String> {
                source.starts_with("@plot(").then(|| "<svg>plotted</svg>".into())
            }
            fn error_at(&self, span: &Range<usize>) -> Option<String> {
                (span.start == self.0).then(|| "`y` isn't defined".into())
            }
            fn number(&self, _: usize) -> Option<String> {
                Some("Figure 2".into())
            }
        }
        let src = "@plot(xmin=0, xmax=1, caption=\"Lines\")\nf(x) = x\n@end(plot)\n\n\
                   @plot(xmin=0, xmax=1)\nf(x) = y\n@end(plot)\n\nEnd";
        let res = Drawn(src.rfind("@plot(").unwrap());
        let html = |sel: Range<usize>| {
            let doc = rinc::analyze(src);
            render(src, doc.document(), sel, &res).into_iter().map(|b| b.html).collect::<Vec<_>>().join("\n")
        };
        let away = html(src.len()..src.len());
        assert_eq!(away.matches("<svg>plotted</svg>").count(), 1, "the one with an error isn't: {away}");
        assert!(away.contains("class=\"w chart\"") && away.contains("<span class=\"caption\">Figure 2: Lines</span>"));
        assert!(away.contains("<span class=\"chart-error\" title=\"`y` isn't defined\">"), "{away}");
        assert!(!html(3..3).contains("<svg>plotted</svg>"), "the caret in it shows its source");
    }

    #[test]
    fn a_formula_with_something_wrong_shows_its_source() {
        /// What the analysis finds wrong, as the editor reports it.
        struct Checked(Vec<rinc::Diagnostic>);
        impl Resources for Checked {
            fn error_at(&self, span: &Range<usize>) -> Option<String> {
                let within = |d: &&rinc::Diagnostic| span.start <= d.span.start && d.span.end <= span.end;
                self.0.iter().find(within).map(|d| d.message.clone())
            }
            fn math_svg(&self, _: &str, _: &rinc::math::Parsed, _: bool) -> Option<String> {
                Some("<svg>drawn</svg>".into())
            }
        }
        // The caret in the paragraph before it.
        let html = |block: &str| -> String {
            let src = format!("Intro\n\n{block}");
            let a = rinc::analyze(src.as_str());
            let res = Checked(a.diagnostics().to_vec());
            render(&src, a.document(), 0..0, &res).into_iter().map(|b| b.html).collect()
        };
        assert!(html("@math()\nx\n@end(math)\n\nEnd").contains("<svg>drawn</svg>"));
        // Its `@math(` left open, it holds no formula: what it runs over shows.
        let open = html("@math(\nx\n\nText");
        assert!(!open.contains("drawn"), "{open}");
        assert!(open.contains("title=\"`@math(` isn't closed\"") && open.contains("Text"), "{open}");
        let junk = html("@math() junk\nx\n@end(math)\n\nEnd");
        assert!(!junk.contains("drawn") && junk.contains("junk"), "{junk}");
        // What is wrong with its opener is said, though its lines are fine.
        let given = html("@math(x)\ny\n@end(math)\n\nEnd");
        assert!(given.contains("<span class=\"math-error\" title=\"`@math()` takes nothing\">"), "{given}");
    }

    #[test]
    fn the_task_box_is_drawn_unless_the_selection_touches_its_marker() {
        let src = "- [x] done\n- [ ] todo";
        let analysis = rinc::analyze(src);
        let BlockKind::List(list) = &analysis.document().blocks[0].kind else { panic!("a list") };
        let marker = list.items[0].marker.clone();
        // Whether the first (checked) item's box is drawn, the selection
        // over `sel`.
        let drawn = |sel: Range<usize>| {
            render(src, analysis.document(), sel, &Drawn).iter().any(|v| {
                v.html.contains(
                    "<span class=\"w lm task done\" contenteditable=\"false\" data-ws=\"0\" data-we=\"5\" role=\"checkbox\" aria-checked=\"true\">",
                )
            })
        };
        // At the start of its content, the caret edits the content.
        assert!(drawn(marker.end..marker.end));
        // At the start of its line, or in it, the marker shows.
        assert!(!drawn(marker.start..marker.start));
        assert!(!drawn(marker.start + 3..marker.start + 3));
        assert!(drawn(src.len()..src.len()));
        for p in 0..=src.len() {
            assert_eq!(drawn(p..p), !task_marker_revealed(&marker, &(p..p)), "at {p}");
        }
        // A selection crossing it shows it too.
        assert!(!drawn(0..marker.end + 2));
        // The other item's box, unchecked.
        assert!(
            render(src, analysis.document(), 0..0, &Drawn).iter().any(|v| v.html.contains("aria-checked=\"false\""))
        );
    }

    #[test]
    fn clicked_widgets_are_edited_inside_their_closing_delimiter() {
        let src = "Inline $α + β$ and\n@img(\"p.png\",\n  width=\"50%\") {#fig}\n\n@math() {#eq}\nx =\n  ∑ y\n@end(math)\n\n\
                   @table()\n@header(a; $b$)\n@row(1; 2; 3)\n@end(table)\n\nNext $c$\n\n@img(\"q.png\")\n\n@math() {#e}\n@end(math)\n\n@callout(note)\n@math()\n@end(math)\n@end(callout)\n\n@math()\n@end(math) x $$\n\n@table(caption=\"Cap\") {#tbl-c}\n@header(c)\n@end(table)\n\nEnd";
        // The source range of each widget, nested ones too.
        let widgets = |sel: Range<usize>| {
            let mut out = Vec::new();
            for vb in render(src, rinc::analyze(src).document(), sel, &Drawn) {
                for (i, _) in vb.html.match_indices("data-ws=\"") {
                    let tag = &vb.html[vb.html[..i].rfind('<').unwrap()..];
                    let tag = &tag[..=tag.find('>').unwrap()];
                    out.push(vb.span.start + num_attr(tag, "data-ws")..vb.span.start + num_attr(tag, "data-we"));
                }
            }
            out
        };
        let away = widgets(src.len()..src.len());
        // Where a click on each, at its start, puts the caret: the widgets
        // it is in drawn, innermost first.
        let st = Session::new(SessionId(1), src.to_owned()).state();
        let caret = |w: &Range<usize>| {
            let mut drawn: Vec<_> = away.iter().filter(|o| o.start <= w.start && w.end <= o.end).cloned().collect();
            drawn.sort_by_key(|r| r.len());
            let g = Gesture { at: w.start, kind: GestureKind::Click { shift: false, command: false, count: 1, drawn } };
            let outcome = dispatch(&targets_at(&st, &g), &g, &st).and_then(|i| i.action.perform(&st));
            match outcome.map(|o| o.effect) {
                Some(Effect::Select(sel)) if sel.is_empty() => sel.head,
                Some(Effect::Source(caret)) => caret,
                other => panic!("a click on {w:?} gave {other:?}"),
            }
        };
        let mut carets: Vec<usize> = away.iter().map(caret).collect();
        carets.sort();
        let mut marked = src.to_owned();
        for &caret in carets.iter().rev() {
            marked.insert(caret, '‸');
        }
        assert_eq!(
            marked,
            "Inline $α + β‸$ and\n@img(\"p.png\",\n  width=\"50%\") {#fig‸}\n\n@math() {#eq}\nx =\n  ∑ y‸\n@end(math)\n\n\
             @table()\n@header(a; $b‸$)\n@row(1; 2‸; 3)\n@end(table)\n\nNext $c‸$\n\n@img(\"q.png\"‸)\n\n@math() {#e}\n‸@end(math)\n\n@callout(note)\n@math()\n‸@end(math)\n@end(callout)\n\n@math()\n‸@end(math) x $$\n\n@table(caption=\"Cap‸\") {#tbl-c}\n@header(c)\n@end(table)\n\nEnd"
        );
        // The caret there shows the source in place of the widget, but in a
        // table, whose source opens.
        let in_table = |w: &&Range<usize>| src[w.start..].starts_with("; 3") || src[w.start..].starts_with("\"Cap");
        for w in away.iter().filter(|w| !in_table(w)) {
            let at = caret(w);
            assert!(widgets(at..at).iter().all(|s| s.start != w.start), "widget at {w:?} still shown");
        }
    }

    #[test]
    fn offsets_are_relative_to_the_block() {
        let a = render("x\n\nsame", rinc::analyze("x\n\nsame").document(), 0..0, &NoResources);
        let b = render("xyz\n\nsame", rinc::analyze("xyz\n\nsame").document(), 0..0, &NoResources);
        assert_eq!(a.last().unwrap().html, b.last().unwrap().html);
    }

    #[test]
    fn escapes_html() {
        let src = "<b>&\"";
        let v = render(src, rinc::analyze(src).document(), 0..0, &NoResources);
        assert!(v[0].html.contains("&lt;b&gt;&amp;&quot;"));
    }

    #[test]
    fn page_breaks_show_as_a_line() {
        let src = "a\n\n\\newpage\n";
        let away = render(src, rinc::analyze(src).document(), 0..0, &NoResources);
        assert!(away[2].html.starts_with("<div class=\"b pagebreak\""), "{}", away[2].html);
        assert!(away[2].html.contains("<span class=\"rule\""), "{}", away[2].html);
    }
}
