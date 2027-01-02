//! The PDF of a document, set by rinpdf: rinee's tree lowered to rinpdf's
//! document, numbered as the editor numbers it.

use std::cell::{self, RefCell};
use std::collections::HashMap;

use rinpdf::doc as pdf;
pub use rinpdf::doc::{FaceFile, Family, Paper};

use crate::csv::{self, Snapshot, Unread};
use crate::diagnostics::{self, Diagnostic};
use crate::quotes::{Quoter, Quotes};
use crate::refs::{self, Numbering};
use rinc::Analysis;
use rinc::ast::{
    Align, Block, BlockKind, Caption, Cell, CellPlace, ContainerKind, DefItem, Document, Figure, Inline, InlineKind,
    Size, Span, Table, TableContent, each_block, each_inline,
};
use rinc::math::Parsed;

/// What the PDF takes from outside the document. Without it, figures
/// can't be drawn and only the bundled fonts are found.
pub trait PdfResources {
    /// The file an image's URL names: a JPEG or PNG to draw.
    fn image(&self, _url: &str) -> Option<Vec<u8>> {
        None
    }

    /// The faces of the font family the front matter's `font` names, from
    /// the document's `fonts` folder or the fonts installed.
    fn font(&self, _family: &str) -> Option<pdf::Family> {
        None
    }

    /// The bytes of the data file `path` names, beside the document, if
    /// there are at most `most`: [`Unread::TooLarge`] if there are more.
    fn data(&self, _path: &str, _most: usize) -> Result<Vec<u8>, Unread> {
        Err(Unread::Missing)
    }
}

struct NoResources;
impl PdfResources for NoResources {}

/// A document's PDF, and the warnings found making it.
#[derive(Debug)]
pub struct Exported {
    pub pdf: Vec<u8>,
    pub warnings: Vec<Diagnostic>,
}

/// The PDF of the analyzed document without outside resources, so no figures; or, when it
/// has errors, every diagnostic found (errors and warnings).
pub fn to_pdf(analysis: &rinc::Analysis) -> Result<Exported, Vec<Diagnostic>> {
    to_pdf_with(analysis, &NoResources)
}

/// The PDF of the analyzed document, with what `res` provides; or, when anything is an
/// error, every diagnostic found, in source order. No PDF is made from a
/// document with errors.
pub fn to_pdf_with(analysis: &rinc::Analysis, res: &dyn PdfResources) -> Result<Exported, Vec<Diagnostic>> {
    let doc = analysis.document();
    let mut diagnostics = diagnostics::check(analysis);
    let (mut lowered, missing, data) = lower_checked(analysis, res);
    diagnostics.extend(missing);
    match font(doc, res) {
        Ok(font) => lowered.font = font,
        Err(d) => diagnostics.push(d),
    }
    let pdf = if diagnostics::has_errors(&diagnostics) {
        None
    } else {
        match rinpdf::pdf(&lowered) {
            Ok(pdf) => {
                for &c in &pdf.missing {
                    let d = Diagnostic::warning(
                        first_place(doc, &data, c),
                        format!("no font has “{c}” (U+{:04X}); the PDF shows a box", u32::from(c)),
                    )
                    .help("set a `font` that has it in the front matter");
                    diagnostics.push(d);
                }
                diagnostics.extend(pdf.problems.iter().map(|p| problem(analysis, p)));
                (!diagnostics::has_errors(&diagnostics)).then_some(pdf.bytes)
            }
            Err(e) => {
                diagnostics.push(Diagnostic::error(font_span(doc), e.to_string()));
                None
            }
        }
    };
    diagnostics::sort(&mut diagnostics);
    match pdf {
        Some(pdf) => Ok(Exported { pdf, warnings: diagnostics }),
        None => Err(diagnostics),
    }
}

/// The error of a layout no page can hold, at its place in the source.
fn problem(analysis: &Analysis, problem: &rinpdf::Problem) -> Diagnostic {
    let text = analysis.text();
    let line = |start: usize| start..start + text[start..].lines().next().map_or(0, str::len);
    match *problem {
        rinpdf::Problem::TooWide { table, need, room } => {
            let (need, room) = (need.ceil(), room.floor());
            Diagnostic::error(line(table), format!("the columns need {need} pt; the page has {room} pt"))
                .help("use fewer columns, or shorter words in them")
        }
        rinpdf::Problem::TooTall { table, row, column, need, room } => {
            let mut cell = None;
            each_block(&analysis.document().blocks, &mut |b| {
                if let BlockKind::Table(t) = &b.kind
                    && b.span.start == table
                {
                    let row = t.grid().and_then(|g| g.rows.get(row));
                    cell = row.and_then(|r| r.cells.get(column)).map(|c| c.span.clone());
                }
            });
            let (need, room) = (need.ceil(), room.floor());
            Diagnostic::error(
                cell.unwrap_or_else(|| line(table)),
                format!("a line of this cell is {need} pt tall; the page has {room} pt"),
            )
            .help("a formula is one line: split it over several")
        }
        rinpdf::Problem::NoteTooTall { note } => {
            let semantics = analysis.semantics();
            let id = semantics.footnotes().iter().find(|f| f.number.is_some_and(|n| n as usize == note));
            let mut place = None;
            each_inline(&analysis.document().blocks, &mut |i| {
                if let (InlineKind::FootnoteRef(name), Some(f), None) = (&i.kind, id, &place)
                    && *name == f.id
                {
                    place = Some(i.span.clone());
                }
            });
            Diagnostic::error(place.unwrap_or(0..0), "this line and its footnotes don't fit on one page")
                .help("shorten the footnote, or move some of it into the text")
        }
    }
}

/// Where `c` first appears in `doc`'s text: in its source when the text is
/// as written, else the run of text holding it, or the path of the file in
/// `data` it is drawn from; the document's start if only rinee's own words
/// have it.
fn first_place(doc: &Document, data: &Snapshot, c: char) -> Span {
    let within = |text: &str, span: &Span| {
        let at = text.find(c)?;
        Some(match text.len() == span.len() {
            true => span.start + at..span.start + at + c.len_utf8(),
            false => span.clone(),
        })
    };
    let in_math = |math: &str, content: &Span| {
        let at = content.start + math.find(c)?;
        Some(at..at + c.len_utf8())
    };
    let mut places: Vec<Span> = Vec::new();
    for e in doc.front_matter.iter().flat_map(|f| &f.entries) {
        places.extend(within(&e.value, &e.value_span));
    }
    each_block(&doc.blocks, &mut |b| match &b.kind {
        BlockKind::CodeBlock { code, code_span, .. } => places.extend(within(code, code_span)),
        BlockKind::MathBlock { math, content, .. } => places.extend(in_math(math, content)),
        BlockKind::Figure(Figure { caption: Some(Caption::Text { text, span }), .. }) => {
            places.extend(text.contains(c).then(|| span.clone()))
        }
        // A chart's own words, and the categories it takes from its file.
        BlockKind::Chart(chart) => {
            places.extend(crate::charts::category_has(chart, data, c).then(|| chart.path_span.clone()));
            let caption = match &chart.caption {
                Some(Caption::Text { text, span }) => Some((text, span)),
                _ => None,
            };
            let quoted = [&chart.xlabel, &chart.ylabel]
                .into_iter()
                .flatten()
                // A series' label, its column by default.
                .chain(chart.series.iter().map(|s| s.label.as_ref().unwrap_or(&s.column)));
            for (text, span) in caption.into_iter().chain(quoted.map(|q| (&q.value, &q.span))) {
                places.extend(text.contains(c).then(|| span.clone()));
            }
        }
        BlockKind::Table(t) => {
            places.extend(t.file().filter(|_| crate::tables::has(t, data, c)).map(|file| file.path_span.clone()));
            if let Some(Caption::Text { text, span }) = &t.caption {
                places.extend(text.contains(c).then(|| span.clone()));
            }
        }
        BlockKind::Plot(plot) => {
            let caption = match &plot.caption {
                Some(Caption::Text { text, span }) => Some((text, span)),
                _ => None,
            };
            let quoted = [&plot.xlabel, &plot.ylabel].into_iter().flatten().map(|q| (&q.value, &q.span));
            for (text, span) in caption.into_iter().chain(quoted) {
                places.extend(text.contains(c).then(|| span.clone()));
            }
        }
        _ => {}
    });
    each_inline(&doc.blocks, &mut |i| {
        places.extend(match &i.kind {
            InlineKind::Text(t) => within(t, &i.span),
            InlineKind::Escape(e) => (*e == c).then(|| i.span.clone()),
            InlineKind::Code { code, content } => within(code, content),
            InlineKind::Math { math, content, .. } => in_math(math, content),
            _ => None,
        })
    });
    places.into_iter().min_by_key(|p| p.start).unwrap_or(0..0)
}

/// Where the front matter names the font, or the document's start.
fn font_span(doc: &Document) -> std::ops::Range<usize> {
    doc.front_matter.as_ref().and_then(|f| f.entry("font")).map_or(0..0, |e| e.value_span.clone())
}

/// The name of the text's font family, as the front matter's `font` gives
/// it: none for STIX Two Text, which is bundled and set by default.
pub fn text_font(doc: &Document) -> Option<&str> {
    let name = doc.front_matter.as_ref().and_then(|f| f.get("font")).map(str::trim).unwrap_or_default();
    let words: Vec<String> = name.split_whitespace().map(str::to_lowercase).collect();
    (!name.is_empty() && words != ["stix", "two", "text"]).then_some(name)
}

/// The text's font family, as the front matter's `font` names it: none for
/// STIX Two Text.
fn font(doc: &Document, res: &dyn PdfResources) -> Result<Option<pdf::Family>, Diagnostic> {
    let Some(name) = text_font(doc) else { return Ok(None) };
    match res.font(name) {
        Some(family) => Ok(Some(family)),
        None => Err(Diagnostic::error(
            font_span(doc),
            format!("The font “{name}” is neither in the document's fonts folder nor installed."),
        )),
    }
}

/// The analyzed document as rinpdf's document.
pub fn lower(analysis: &Analysis) -> pdf::Document {
    lower_with(analysis, &NoResources)
}

/// The analyzed document as rinpdf's document, with what `res` provides.
pub fn lower_with(analysis: &Analysis, res: &dyn PdfResources) -> pdf::Document {
    lower_checked(analysis, res).0
}

/// The analyzed document as rinpdf's document, with what `res`
/// provides, what it couldn't provide (images that can't be read or
/// drawn, and formulas it can't typeset), and the data files read for it.
fn lower_checked(analysis: &Analysis, res: &dyn PdfResources) -> (pdf::Document, Vec<Diagnostic>, Snapshot) {
    let doc = analysis.document();
    let fm = doc.front_matter.as_ref();
    let get = |key| fm.and_then(|f| f.get(key)).map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned);
    let settings = analysis.semantics().settings();
    let paper = match settings.paper {
        rinc::front_matter::Paper::A4 => pdf::Paper::A4,
        rinc::front_matter::Paper::Letter => pdf::Paper::Letter,
    };
    let font_size = settings.font_size;
    let numbering = refs::numbering(analysis);
    let mut defs = HashMap::new();
    footnote_defs(&doc.blocks, &mut defs);
    let slugs = analysis.semantics().anchors().iter().map(|a| (a.at, a.slug.clone())).collect();
    let quotes = Quotes::for_lang(fm.and_then(|f| f.get("lang")).unwrap_or(""));
    let quoter = RefCell::new(Quoter::new(quotes));
    let em = em(analysis.semantics().settings());
    let diagnostics = RefCell::default();
    let bibliography = crate::cite::bibliography(analysis);
    let depth = cell::Cell::new(0);
    // Always wanted, so always read.
    let data = Snapshot::read(
        csv::paths(doc).iter().map(String::as_str),
        &Snapshot::default(),
        0,
        |path, most| res.data(path, most),
        || true,
    )
    .unwrap_or_default();
    let l = Lower {
        anchors: analysis.semantics().anchor_index(),
        numbering: &numbering,
        bibliography,
        slugs,
        res,
        quotes,
        quoter,
        depth,
        em,
        data,
        diagnostics,
        past_budget: crate::plots::past_budget(doc),
        budget: RefCell::default(),
    };
    // The footnotes in the order the text refers to them.
    let count = numbering.footnotes.values().map(|(n, _)| *n).max().unwrap_or(0);
    let mut notes = vec![Vec::new(); count];
    for (id, (n, _)) in &numbering.footnotes {
        if let (Some(blocks), Some(slot)) = (defs.get(id.as_str()), n.checked_sub(1).and_then(|i| notes.get_mut(i))) {
            *slot = l.blocks(blocks);
        }
    }
    let blocks = l.blocks(&doc.blocks);
    let lowered = pdf::Document {
        title: get("title"),
        subtitle: get("subtitle"),
        author: get("author"),
        date: get("date"),
        // Plain text.
        abstract_: get("abstract").map(|a| {
            let text = Quoter::new(quotes).text(&a);
            (crate::locale::of(doc).abstract_.to_owned(), vec![pdf::Inline::Text(text)])
        }),
        lang: get("lang"),
        toc: settings.toc.then(|| crate::locale::of(doc).outline.to_owned()),
        paper,
        font_size,
        font: None,
        blocks,
        notes,
    };
    (lowered, l.diagnostics.into_inner(), l.data)
}

/// The anchor of a source's entry in the list: a name no label can have.
fn source_anchor(id: &str) -> String {
    format!("@{id}")
}

/// The colors a container is drawn in: a callout's, as the editor shows it
/// (styles.css); a math environment's gray bar.
struct Look {
    bar: [u8; 3],
    heading: Option<[u8; 3]>,
    background: Option<[u8; 3]>,
}

impl Look {
    fn of(kind: ContainerKind) -> Self {
        use ContainerKind as K;
        const MUTED: [u8; 3] = [139, 148, 158];
        // The callout's color, and how much of it, in percent, tints its background.
        let (color, tint) = match kind {
            K::Note => ([37, 99, 235], 7),
            K::Tip => ([5, 150, 105], 7),
            K::Warning => ([217, 119, 6], 8),
            K::Important => ([124, 58, 237], 7),
            K::Caution => ([220, 38, 38], 7),
            // Its heading in the text's color.
            K::Details => return Self { bar: MUTED, heading: None, background: Some(tinted(MUTED, 8)) },
            K::Theorem | K::Lemma | K::Definition | K::Proof | K::Example => {
                return Self { bar: [153; 3], heading: None, background: None };
            }
        };
        Self { bar: color, heading: Some(color), background: Some(tinted(color, tint)) }
    }
}

/// `percent` of `color` on white, rounded as CSS's `color-mix` is.
fn tinted(color: [u8; 3], percent: u8) -> [u8; 3] {
    color.map(|c| 255 - (((255 - u16::from(c)) * u16::from(percent) + 50) / 100) as u8)
}

/// The body text's size in points, which `em` sizes are measured in.
pub fn em(settings: &rinc::front_matter::Settings) -> f32 {
    settings.font_size.unwrap_or(11.0)
}

/// The size in pixels, wide then high, of an image the PDF can draw, from
/// its header alone.
pub fn image_size(data: &[u8]) -> Option<(u32, u32)> {
    rinpdf::image_size(data)
}

/// An image's `width` or `height`: a number and its unit, `%` of the
/// column (up to 100), `cm`, `mm`, `in`, `pt`, `em` (of `em` points) or
/// `px` (96 to an inch).
pub(crate) fn length(v: &str, em: f32) -> Option<pdf::Length> {
    let units =
        [("%", 0.0), ("cm", 72.0 / 2.54), ("mm", 72.0 / 25.4), ("in", 72.0), ("pt", 1.0), ("em", em), ("px", 0.75)];
    let (n, per) = units.iter().find_map(|(u, per)| v.strip_suffix(u).map(|n| (n, *per)))?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let written = match n.split_once('.') {
        Some((whole, frac)) => digits(whole) && digits(frac),
        None => digits(n),
    };
    let n: f32 = n.parse().ok().filter(|n: &f32| written && *n > 0.0)?;
    match per {
        0.0 => (n <= 100.0).then_some(pdf::Length::Percent(n)),
        // Too large to measure in points is no size.
        _ => Some(n * per).filter(|p| p.is_finite()).map(pdf::Length::Points),
    }
}

/// Each footnote's text, by id, wherever it is defined.
fn footnote_defs<'a>(blocks: &'a [Block], out: &mut HashMap<&'a str, &'a [Block]>) {
    for b in blocks {
        match &b.kind {
            BlockKind::FootnoteDef { id, blocks } => {
                out.entry(id).or_insert(blocks);
            }
            BlockKind::Quote(inner) | BlockKind::Container { blocks: inner, .. } => footnote_defs(inner, out),
            BlockKind::List(l) => l.items.iter().for_each(|it| footnote_defs(&it.blocks, out)),
            BlockKind::DefList(items) => items.iter().flat_map(DefItem::parts).for_each(|bs| footnote_defs(bs, out)),
            _ => {}
        }
    }
}

struct Lower<'a> {
    /// The language's quotes, curled in each paragraph's text as the other
    /// exports curl them; `depth` is how deep in a paragraph's inlines.
    quotes: Quotes,
    quoter: RefCell<Quoter>,
    depth: cell::Cell<usize>,
    anchors: rinc::semantics::AnchorIndex<'a>,
    numbering: &'a Numbering,
    /// The citations and the list of sources, in the citation style.
    bibliography: crate::cite::Bibliography,
    /// Each heading's slug, a name `#` links use, by where it starts.
    slugs: HashMap<usize, String>,
    /// The text's size, in points: an `em` of an image's size.
    em: f32,
    res: &'a dyn PdfResources,
    /// The data files charts draw from, read for this lowering alone.
    data: Snapshot,
    /// What the resources couldn't provide, and what the PDF can't set.
    diagnostics: RefCell<Vec<Diagnostic>>,
    /// Where the plots past the document's budget start: they aren't
    /// sampled.
    past_budget: Vec<usize>,
    /// What tables may still draw from files.
    budget: RefCell<crate::tables::Budget>,
}

impl Lower<'_> {
    /// The formula `math`, written at `content` of the source, for rinpdf; set
    /// as written, with an error, if the PDF can't typeset it yet. (Every
    /// formula that parses is typeset today: this keeps a gap, should one
    /// open, from passing quietly.)
    fn formula(&self, math: &str, parsed: &Parsed, content: &rinc::ast::Span) -> pdf::Formula {
        let (formula, untypeset) = crate::math::typeset(math, parsed);
        if let Some(part) = untypeset {
            let at = content.start + part.start..content.start + part.end;
            let d = Diagnostic::error(at, format!("the PDF can't typeset `{}` yet", &math[part]))
                .help("write the formula with what the PDF typesets");
            self.diagnostics.borrow_mut().push(d);
        }
        formula
    }

    /// How the block starting at `b` is numbered where it stands.
    fn mark(&self, b: &Block) -> Option<&str> {
        self.numbering.blocks.get(&b.span.start).map(String::as_str)
    }

    /// The blocks, each after the anchors references and `#` links to it
    /// go to: its label, and a heading's slug.
    fn blocks(&self, blocks: &[Block]) -> Vec<pdf::Block> {
        let mut out = Vec::with_capacity(blocks.len());
        for b in blocks {
            let label = match &b.kind {
                BlockKind::Heading { label, .. }
                | BlockKind::MathBlock { label, .. }
                | BlockKind::Container { label, .. }
                | BlockKind::Table(Table { label, .. }) => label.as_ref(),
                BlockKind::Figure(f) => f.label.as_ref(),
                BlockKind::Chart(c) => c.label.as_ref(),
                BlockKind::Plot(p) => p.label.as_ref(),
                _ => None,
            };
            let slug = self.slugs.get(&b.span.start).filter(|s| Some(*s) != label);
            out.extend(label.into_iter().chain(slug).map(|name| pdf::Block::Anchor(name.clone())));
            out.extend(self.block(b));
        }
        out
    }

    /// A figure's or a table's caption: its number, then its caption.
    fn figure_caption(&self, b: &Block, written: Option<&Caption>) -> Vec<pdf::Inline> {
        let mut caption: Vec<_> = self.mark(b).map(|m| pdf::Inline::Text(m.to_owned())).into_iter().collect();
        if let Some(c) = written {
            if !caption.is_empty() {
                caption.push(pdf::Inline::Text(": ".into()));
            }
            match c {
                Caption::Text { text, .. } => caption.push(pdf::Inline::Text(text.clone())),
                Caption::Format { inlines, .. } => caption.extend(self.inlines(inlines)),
            }
        }
        caption
    }

    fn block(&self, b: &Block) -> Option<pdf::Block> {
        Some(match &b.kind {
            BlockKind::Paragraph(content) => pdf::Block::Paragraph(self.inlines(content)),
            BlockKind::Heading { level, content, .. } => {
                let mut text = self.inlines(content);
                if let Some(n) = self.mark(b) {
                    text.insert(0, pdf::Inline::Text(format!("{n} ")));
                }
                pdf::Block::Heading { level: *level, content: text }
            }
            BlockKind::Figure(f) => {
                let path = f.path.clone();
                let size = |s: &Option<Size>| s.as_ref().and_then(|s| length(&s.value, self.em));
                let caption = self.figure_caption(b, f.caption.as_ref());
                // Only a figure the document check passes is read: a PNG or
                // JPEG of the document's own.
                let wanted = diagnostics::figure_is_drawable(&path) && crate::rin::own_image_path(&path).is_some();
                let image = if wanted { self.res.image(&path) } else { None };
                let problem = match &image {
                    None => Some(format!("can't read the image `{path}`")),
                    Some(data) if !rinpdf::can_draw(data) => {
                        Some(format!("`{path}` isn't a PNG or JPEG rinee can read"))
                    }
                    Some(_) => None,
                };
                if let Some(problem) = problem.filter(|_| wanted) {
                    let d = Diagnostic::error(f.path_span.clone(), problem)
                        .help("put the file at that path, relative to the document");
                    self.diagnostics.borrow_mut().push(d);
                }
                let (width, height) = (size(&f.width), size(&f.height));
                pdf::Block::Figure { path, image, width, height, caption }
            }
            BlockKind::CodeBlock { code, .. } => pdf::Block::Code(code.clone()),
            BlockKind::MathBlock { math, content, formula, .. } => pdf::Block::Math {
                formula: self.formula(math, formula, content),
                number: self.mark(b).map(str::to_owned),
            },
            BlockKind::Quote(inner) => pdf::Block::Quote(self.blocks(inner)),
            BlockKind::List(list) => {
                let items = list.items.iter().enumerate().map(|(i, item)| {
                    let marker = match (item.task, list.ordered) {
                        (Some(true), _) => "[x]".to_owned(),
                        (Some(false), _) => "[ ]".to_owned(),
                        (None, true) => format!("{}.", list.start + i as u64),
                        (None, false) => "•".to_owned(),
                    };
                    (marker, self.blocks(&item.blocks))
                });
                pdf::Block::List { tight: list.tight, items: items.collect() }
            }
            BlockKind::DefList(items) => pdf::Block::Definitions(
                items
                    .iter()
                    .map(|item| {
                        let defs = item.defs.iter().map(|d| self.blocks(&d.blocks)).collect();
                        (self.inlines(item.term_inlines()), defs)
                    })
                    .collect(),
            ),
            BlockKind::Table(t) => {
                let cell = |c: &Cell| match c.place {
                    CellPlace::Own { columns, rows } => {
                        pdf::Cell::Own { content: self.inlines(&c.content), columns, rows }
                    }
                    CellPlace::Joined { .. } => pdf::Cell::Joined,
                };
                let align = |a: &Align| match a {
                    Align::Left => pdf::Align::Left,
                    Align::Center => pdf::Align::Center,
                    Align::Right => pdf::Align::Right,
                };
                let (aligns, headers, rows) = match &t.content {
                    TableContent::Rows(grid) => {
                        let rows = grid.rows.iter().map(|r| r.cells.iter().map(cell).collect()).collect();
                        (t.aligns.iter().map(align).collect(), grid.headers, rows)
                    }
                    TableContent::File(file) => {
                        // Read only if the document's check passes its path.
                        let source = self.data.get(&file.path)?;
                        let resolved = crate::tables::resolve(t, file, &source.table).and_then(|(table, warnings)| {
                            self.budget.borrow_mut().take(file, table.cost()).map_err(|d| vec![d])?;
                            Ok((table, warnings))
                        });
                        match resolved {
                            Ok((table, warnings)) => {
                                self.diagnostics.borrow_mut().extend(warnings);
                                // Text as it is: its quotes stay straight.
                                let cell = |text: &str| {
                                    let mut content = Vec::new();
                                    for (i, line) in crate::tables::lines(text).enumerate() {
                                        content.extend((i > 0).then_some(pdf::Inline::Break));
                                        content.extend((!line.is_empty()).then(|| pdf::Inline::Text(line.to_owned())));
                                    }
                                    pdf::Cell::Own { content, columns: 1, rows: 1 }
                                };
                                let rows = table.rows().map(|row| row.map(cell).collect()).collect();
                                (table.aligns().iter().map(align).collect(), 1, rows)
                            }
                            Err(errors) => {
                                self.diagnostics.borrow_mut().extend(errors);
                                return None;
                            }
                        }
                    }
                };
                pdf::Block::Table(pdf::Table {
                    // Where it is, for what is wrong with its layout.
                    id: b.span.start,
                    aligns,
                    headers,
                    rows,
                    caption: self.figure_caption(b, t.caption.as_ref()),
                })
            }
            BlockKind::Container { kind, title, blocks, .. } => {
                let kind = &crate::html::shown_kind(*kind);
                let name = self.mark(b).unwrap_or(crate::locale::container_name(*kind));
                let mut heading = vec![pdf::Inline::Text(name.to_owned())];
                if let Some(title) = title {
                    heading.push(pdf::Inline::Text(" — ".into()));
                    heading.extend(self.inlines(&title.content));
                }
                let look = Look::of(*kind);
                if let Some(rgb) = look.heading {
                    let [r, g, b] = rgb;
                    heading = vec![pdf::Inline::Color { rgba: [r, g, b, 255], background: false, children: heading }];
                }
                pdf::Block::Callout { heading, blocks: self.blocks(blocks), bar: look.bar, background: look.background }
            }
            // Footnotes are set after the text.
            BlockKind::FootnoteDef { .. } => return None,
            BlockKind::ThematicBreak => pdf::Block::Rule,
            BlockKind::PageBreak => pdf::Block::PageBreak,
            // A declaration: what cites it shows it.
            BlockKind::Chart(c) => {
                // Only a chart the document check passes has its file read: a
                // CSV file of the document's own.
                let source = self.data.get(&c.path)?;
                match crate::charts::lower(c, &source.table, self.em) {
                    Ok(chart) => pdf::Block::Chart { chart, caption: self.figure_caption(b, c.caption.as_ref()) },
                    // No PDF is made of a document with errors.
                    Err(errors) => {
                        self.diagnostics.borrow_mut().extend(errors);
                        return None;
                    }
                }
            }
            // A plot with errors, or past the budget, which the document's
            // check reports, isn't drawn.
            BlockKind::Plot(_) if self.past_budget.contains(&b.span.start) => return None,
            BlockKind::Plot(p) => {
                let (chart, warnings) = crate::plots::lower(p, self.em)?;
                self.diagnostics.borrow_mut().extend(warnings);
                pdf::Block::Chart { chart, caption: self.figure_caption(b, p.caption.as_ref()) }
            }
            BlockKind::Source(_) => return None,
            // Each entry after an anchor its citations link to.
            BlockKind::References => pdf::Block::List {
                tight: true,
                items: self
                    .bibliography
                    .entries
                    .iter()
                    .map(|e| {
                        let text = pdf::Block::Paragraph(self.inlines(&e.text));
                        (e.label.clone(), vec![pdf::Block::Anchor(source_anchor(&e.id)), text])
                    })
                    .collect(),
            },
        })
    }

    fn inlines(&self, inlines: &[Inline]) -> Vec<pdf::Inline> {
        let depth = self.depth.get();
        if depth == 0 {
            *self.quoter.borrow_mut() = Quoter::new(self.quotes);
        }
        self.depth.set(depth + 1);
        let out = inlines.iter().map(|i| self.inline(i)).collect();
        self.depth.set(depth);
        out
    }

    /// Notes what comes before the next text, for its quotes.
    fn skip(&self, before: Option<char>) {
        self.quoter.borrow_mut().skip(before);
    }

    fn inline(&self, i: &Inline) -> pdf::Inline {
        let text = |t: String| pdf::Inline::Text(t);
        // Formulas and notes stand as objects before what follows.
        if matches!(i.kind, InlineKind::Math { .. } | InlineKind::FootnoteRef(_)) {
            self.skip(Some('\u{FFFC}'));
        }
        match &i.kind {
            InlineKind::Text(t) => text(self.quoter.borrow_mut().text(t)),
            // An escaped quote stays straight.
            InlineKind::Escape(c) => {
                self.skip(Some(*c));
                text(c.to_string())
            }
            InlineKind::SoftBreak => {
                self.skip(Some(' '));
                text(" ".into())
            }
            InlineKind::HardBreak => {
                self.skip(Some('\n'));
                pdf::Inline::Break
            }
            InlineKind::Code { code, .. } => {
                self.skip(code.chars().last());
                pdf::Inline::Code(code.clone())
            }
            InlineKind::Math { math, content, formula } => pdf::Inline::Math(self.formula(math, formula, content)),
            InlineKind::Emph(c) => pdf::Inline::Emph(self.inlines(c)),
            InlineKind::Strong(c) => pdf::Inline::Strong(self.inlines(c)),
            InlineKind::Strike(c) => pdf::Inline::Strike(self.inlines(c)),
            InlineKind::Highlight(c) => pdf::Inline::Highlight(self.inlines(c)),
            InlineKind::Sub(c) => pdf::Inline::Sub(self.inlines(c)),
            InlineKind::Sup(c) => pdf::Inline::Sup(self.inlines(c)),
            InlineKind::Color { color, background, children } => pdf::Inline::Color {
                rgba: [color.r, color.g, color.b, color.a],
                background: *background,
                children: self.inlines(children),
            },
            InlineKind::Link { url, children, .. } => match url.strip_prefix('#') {
                Some(name) if self.anchors.get(name).is_some() => {
                    pdf::Inline::Ref { target: name.to_owned(), children: self.inlines(children) }
                }
                _ => pdf::Inline::Link { url: url.clone(), children: self.inlines(children) },
            },
            InlineKind::Ref(label) => {
                let target = self.numbering.targets.get(label);
                let read = target.map_or_else(|| format!("@{label}"), |t| t.text.clone());
                self.skip(read.chars().last());
                if target.is_some() {
                    pdf::Inline::Ref { target: label.clone(), children: vec![text(read)] }
                } else {
                    text(read)
                }
            }
            // As the style reads it, linked to the first source's entry (a
            // citation names one at least: `Analysis::validate`).
            InlineKind::Cite(cited) => {
                let read = self.bibliography.citations.get(&i.span.start).cloned().unwrap_or_default();
                self.skip(read.chars().last());
                let target = source_anchor(&cited[0].source);
                pdf::Inline::Ref { target, children: vec![text(read)] }
            }
            InlineKind::FootnoteRef(id) => match self.numbering.footnotes.get(id) {
                Some((n, _)) if *n > 0 => pdf::Inline::Note(*n),
                _ => text(format!("[^{id}]")),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pdf::{Block as B, Inline as I};

    fn lowered(src: &str) -> pdf::Document {
        lower(&rinc::analyze(src))
    }

    fn t(s: &str) -> I {
        I::Text(s.into())
    }

    #[test]
    fn the_abstract_has_a_heading_in_the_language() {
        let doc = lowered("---\nlang: de\nabstract: Kurz \"gesagt\".\n---\n");
        assert_eq!(doc.abstract_, Some(("Zusammenfassung".into(), vec![t("Kurz „gesagt“.")])));
        assert_eq!(lowered("---\nabstract:  \n---\n").abstract_, None);
    }

    #[test]
    fn toc_asks_for_contents_in_the_language() {
        assert_eq!(lowered("---\ntoc: true\nlang: fr\n---\n").toc.as_deref(), Some("Table des matières"));
        assert_eq!(lowered("---\ntoc: no\n---\n").toc, None);
        assert_eq!(lowered("").toc, None);
    }

    #[test]
    fn quotes_curl_as_the_language_has_them() {
        let para = |src: &str| match lowered(src).blocks.into_iter().next() {
            Some(B::Paragraph(p)) => p,
            b => panic!("{b:?}"),
        };
        assert_eq!(para("\"Hi,\" it's 5'.")[0], t("“Hi,” it’s 5′."));
        assert_eq!(para("---\nlang: de\n---\n\"Ja\" `\"`\\\"")[0], t("„Ja“ "));
        let p = para("---\nlang: de\n---\n\"Ja\" `\"`\\\"");
        assert_eq!(p[2], t("\""), "escaped, it stays straight");
    }

    #[test]
    fn labels_and_slugs_are_anchors_links_go_to() {
        let doc =
            lowered("# Intro {#intro}\n\n## Next Part\n\nSee @ref(intro), [next](#next-part) and [web](#nowhere).\n");
        assert_eq!(doc.blocks[0], B::Anchor("intro".into()), "the label; the slug is the same");
        assert_eq!(doc.blocks[2], B::Anchor("next-part".into()));
        let B::Paragraph(p) = &doc.blocks[4] else { panic!("{:?}", doc.blocks[4]) };
        assert_eq!(p[1], I::Ref { target: "intro".into(), children: vec![t("Intro")] });
        assert_eq!(p[3], I::Ref { target: "next-part".into(), children: vec![t("next")] });
        assert!(matches!(&p[5], I::Link { url, .. } if url == "#nowhere"), "{:?}", p[5]);
    }

    #[test]
    fn figures_take_their_set_size() {
        let size = |args: &str| match lowered(&format!("@img(\"a.png\", {args})\n")).blocks.last() {
            Some(B::Figure { width, height, .. }) => (*width, *height),
            b => panic!("{b:?}"),
        };
        use pdf::Length::{Percent, Points};
        assert_eq!(size("width=\"60%\""), (Some(Percent(60.0)), None));
        assert_eq!(size("width=\"1in\", height=\"96px\""), (Some(Points(72.0)), Some(Points(72.0))));
        assert_eq!(size("width=\"2em\""), (Some(Points(22.0)), None));
        assert_eq!(size("width=\"-3cm\", height=\"x\""), (None, None), "not a size");
        assert_eq!(size("width=\"96\", height=\"150%\""), (None, None), "no unit; over the column");
        let huge = format!("width=\"2{}cm\"", "0".repeat(38));
        assert_eq!(size(&huge), (None, None), "too large to measure in points");
    }

    #[test]
    fn figures_take_their_image_from_the_resources() {
        struct Cat;
        impl PdfResources for Cat {
            fn image(&self, url: &str) -> Option<Vec<u8>> {
                (url == "cat.png").then(|| b"bytes".to_vec())
            }
        }
        let doc = lower_with(&rinc::analyze("@img(\"cat.png\")\n\n@img(\"dog.png\")\n"), &Cat);
        let images: Vec<_> = doc
            .blocks
            .iter()
            .map(|b| match b {
                B::Figure { image, .. } => image.clone(),
                _ => panic!("{b:?}"),
            })
            .collect();
        assert_eq!(images, [Some(b"bytes".to_vec()), None]);
    }

    /// Data files: `sales.csv` and `big.csv`, counting each read.
    struct Data(cell::Cell<usize>);
    impl PdfResources for Data {
        fn data(&self, path: &str, _: usize) -> Result<Vec<u8>, Unread> {
            self.0.set(self.0.get() + 1);
            match path {
                "sales.csv" => Ok(b"month,revenue\nJan,3\nFeb,5\n".to_vec()),
                "big.csv" => Err(Unread::TooLarge),
                "crab.csv" => Ok("m,🦀,v\nJan,1,2\n".as_bytes().to_vec()),
                "crabs.csv" => Ok("m,n,v\n🦀,1,2\n🐙,2,3\n".as_bytes().to_vec()),
                "empty.csv" => Ok(b"a,b\n".to_vec()),
                "quotes.csv" => Ok(b"a,b\n\"\"\"**x**\"\" isn't\",^\n".to_vec()),
                "wide.csv" => Ok(format!("{}\n", vec!["wwwwwwwwwwww"; 100].join(",")).repeat(2).into_bytes()),
                "bench.csv" => Ok(b"size,ms\n10,1.5\n1000,40\n".to_vec()),
                _ => Err(Unread::Missing),
            }
        }
    }

    #[test]
    fn charts_take_their_data_from_the_resources_once_a_file() {
        let src = "@chart(\"sales.csv\", x=\"month\", caption=\"Sales\") {#fig-s}\n@bar(\"revenue\")\n@end(chart)\n\n\
                   @chart(\"sales.csv\", x=\"month\")\n@line(\"revenue\")\n@end(chart)\n\nSee @ref(fig-s).\n";
        let data = Data(cell::Cell::new(0));
        let doc = lower_with(&rinc::analyze(src), &data);
        assert_eq!(data.0.get(), 1, "read once for both charts");
        let charts: Vec<_> = doc.blocks.iter().filter(|b| matches!(b, B::Chart { .. })).collect();
        assert_eq!(charts.len(), 2);
        let B::Chart { chart, caption } = charts[0] else { unreachable!() };
        assert_eq!(caption, &[I::Text("Figure 1".into()), I::Text(": ".into()), I::Text("Sales".into())]);
        let pdf::Plot::Cartesian { categories, .. } = &chart.plot else { panic!("{chart:?}") };
        assert_eq!(categories, &["Jan", "Feb"]);
        assert!(doc.blocks.contains(&B::Anchor("fig-s".into())), "its label is a place to go");
        assert!(to_pdf_with(&rinc::analyze(src), &data).is_ok());
    }

    #[test]
    fn charts_of_every_kind_share_one_reading_of_a_file() {
        let src = "@chart(\"bench.csv\", x=\"size\")\n@bar(\"ms\")\n@line(\"ms\")\n@end(chart)\n\n\
                   @chart(\"./bench.csv\", category=\"size\")\n@pie(\"ms\")\n@end(chart)\n\n\
                   @chart(\"bench.csv\", x=\"size\")\n@scatter(\"ms\")\n@end(chart)\n";
        let data = Data(cell::Cell::new(0));
        let doc = lower_with(&rinc::analyze(src), &data);
        assert_eq!(data.0.get(), 1);
        let plots: Vec<_> = (doc.blocks.iter())
            .filter_map(|b| if let B::Chart { chart, .. } = b { Some(&chart.plot) } else { None })
            .collect();
        let [
            pdf::Plot::Cartesian { categories, series, .. },
            pdf::Plot::Pie { values, .. },
            pdf::Plot::Scatter { series: points, .. },
        ] = plots[..]
        else {
            panic!("{plots:?}")
        };
        assert_eq!((categories.len(), series.len()), (2, 2));
        assert_eq!(series[0].values, [Some(1.5), Some(40.0)]);
        assert_eq!(values, &[1.5, 40.0]);
        assert_eq!(points[0].points, [(10.0, 1.5), (1000.0, 40.0)]);
    }

    #[test]
    fn a_files_table_is_its_header_and_rows_as_they_are() {
        let table = "@table(\"quotes.csv\", columns=[\"b\", \"a\"], align=[right, left], caption=\"Q\") {#t}";
        let src = format!("\"He said\"\n\n{table}\n\n@table(\"./quotes.csv\")\n\nSee @ref(t).\n");
        let data = Data(cell::Cell::new(0));
        let analysis = rinc::analyze(src.as_str());
        let doc = lower_with(&analysis, &data);
        assert_eq!(data.0.get(), 1, "read once for both");
        let tables: Vec<_> =
            doc.blocks.iter().filter_map(|b| if let B::Table(t) = b { Some(t) } else { None }).collect();
        assert_eq!((tables.len(), tables[0].headers), (2, 1));
        assert_eq!(tables[0].aligns, [pdf::Align::Right, pdf::Align::Left]);
        assert_eq!(tables[0].caption, [t("Table 1"), t(": "), t("Q")]);
        let own = |text: &str| pdf::Cell::Own { content: vec![t(text)], columns: 1, rows: 1 };
        // Its quotes stay straight, and nothing in it is markup.
        assert_eq!(tables[0].rows, [[own("b"), own("a")], [own("^"), own("\"**x**\" isn't")]]);
        assert!(to_pdf_with(&analysis, &data).is_ok());
    }

    #[test]
    fn a_files_table_that_cant_be_drawn_stops_the_export_and_a_character_no_font_has_doesnt() {
        let said = |src: &str| -> Vec<(String, String)> {
            let found = match to_pdf_with(&rinc::analyze(src), &Data(cell::Cell::new(0))) {
                Ok(exported) => exported.warnings,
                Err(errors) => errors,
            };
            found.into_iter().map(|d| (src[d.span].to_owned(), d.message)).collect()
        };
        let one = |at: &str, message: &str| vec![(at.to_owned(), message.to_owned())];
        assert_eq!(said("@table(\"gone.csv\")"), one("\"gone.csv\"", "can't read the file `gone.csv`"));
        assert_eq!(
            said("@table(\"../a.csv\")"),
            one("\"../a.csv\"", "a table's data is a file in the document's folder")
        );
        assert_eq!(said("@table(\"sales.csv\", columns=[\"x\"])"), one("\"x\"", "`sales.csv` has no column `x`"));
        let crab = "no font has “🦀” (U+1F980); the PDF shows a box";
        assert_eq!(said("Text\n\n@table(\"crab.csv\")"), one("\"crab.csv\"", crab));
        // A column that isn't drawn has none.
        assert_eq!(said("@table(\"crab.csv\", columns=[\"m\", \"v\"])"), []);
        let empty = "`empty.csv` has no rows after its header";
        assert_eq!(said("@table(\"empty.csv\")"), one("\"empty.csv\"", empty));
        assert_eq!(
            said("@table(caption=\"🦀\")\n@header(a)\n@end(table)"),
            one("\"🦀\"", crab),
            "nor one of its caption"
        );
        let wide = said("@table(\"wide.csv\")");
        assert!(wide.len() == 1 && wide[0].0 == "@table(\"wide.csv\")" && wide[0].1.starts_with("the columns need"));
    }

    #[test]
    fn a_documents_tables_draw_so_much_from_files_in_all() {
        // Of 20,000 cells, of 2, and of 600 KiB of text.
        struct Big;
        impl PdfResources for Big {
            fn data(&self, path: &str, _: usize) -> Result<Vec<u8>, Unread> {
                Ok(match path {
                    "cells.csv" => format!("{}\n", vec!["1"; 100].join(",")).repeat(200),
                    "text.csv" => format!("a\n{}\n", "word ".repeat(120 << 10)),
                    _ => "a\n1\n".to_owned(),
                }
                .into_bytes())
            }
        }
        // The path of each table refused, and how many aren't.
        let drawn = |src: &str| {
            let analysis = rinc::analyze(src);
            let (doc, errors, _) = lower_checked(&analysis, &Big);
            let refused: Vec<usize> = errors.iter().map(|d| src[..d.span.start].matches("@table").count()).collect();
            (refused, doc.blocks.iter().filter(|b| matches!(b, B::Table(_))).count())
        };
        let cells = "@table(\"cells.csv\")\n\n";
        assert_eq!(drawn(&cells.repeat(5)), (vec![], 5));
        assert_eq!(
            drawn(&format!("@table(\"small.csv\")\n\n{}@table(\"small.csv\")\n", cells.repeat(5))),
            (vec![6], 6)
        );
        assert_eq!(drawn("@table(\"text.csv\")\n\n@table(\"text.csv\")\n\n@table(\"small.csv\")\n"), (vec![2], 2));
    }

    #[test]
    fn a_scatter_chart_is_a_figure_of_points() {
        let src = "@chart(\"bench.csv\", x=\"size\", caption=\"Timings\") {#fig-t}\n@scatter(\"ms\")\n@end(chart)\n\n\
                   See @ref(fig-t).\n";
        let data = Data(cell::Cell::new(0));
        let doc = lower_with(&rinc::analyze(src), &data);
        let Some(B::Chart { chart, caption }) = doc.blocks.iter().find(|b| matches!(b, B::Chart { .. })) else {
            panic!("{:?}", doc.blocks)
        };
        assert_eq!(caption, &[I::Text("Figure 1".into()), I::Text(": ".into()), I::Text("Timings".into())]);
        let pdf::Plot::Scatter { series, .. } = &chart.plot else { panic!("{chart:?}") };
        assert_eq!(series[0].points, [(10.0, 1.5), (1000.0, 40.0)]);
        assert!(doc.blocks.contains(&B::Anchor("fig-t".into())), "its label is a place to go");
        assert!(to_pdf_with(&rinc::analyze(src), &data).is_ok());
    }

    #[test]
    fn plots_are_figures_drawn_with_their_sampling_warnings() {
        let src = "@plot(xmin=-5, xmax=5, caption=\"Functions\") {#fig-f}\nf(x) = x^2\ng(x) = @sqrt(-1 - x^2)\n@end(plot)\n\n\
                   See @ref(fig-f).\n";
        let doc = lower(&rinc::analyze(src));
        let Some(B::Chart { chart, caption }) = doc.blocks.iter().find(|b| matches!(b, B::Chart { .. })) else {
            panic!("{:?}", doc.blocks)
        };
        assert_eq!(caption, &[I::Text("Figure 1".into()), I::Text(": ".into()), I::Text("Functions".into())]);
        let pdf::Plot::Functions { x, curves, .. } = &chart.plot else { panic!("{chart:?}") };
        assert_eq!((*x, curves.len()), ((-5.0, 5.0), 2));
        assert!(doc.blocks.contains(&B::Anchor("fig-f".into())));
        let exported = to_pdf(&rinc::analyze(src)).expect("a warning doesn't stop the export");
        let warned: Vec<(&str, &str)> =
            exported.warnings.iter().map(|d| (&src[d.span.clone()], d.message.as_str())).collect();
        assert_eq!(warned, [("g", "no sampled x between -5 and 5 gives `g` a real value")]);
        // One with errors isn't.
        assert!(to_pdf(&rinc::analyze("@plot(xmin=0, xmax=1)\nf(x) = y\n@end(plot)\n")).is_err());
    }

    #[test]
    fn a_character_no_font_has_in_a_series_column_named_in_the_legend_is_warned_of_there() {
        let src = "@chart(\"crab.csv\", x=\"m\")\n@bar(\"🦀\")\n@bar(\"v\")\n@end(chart)\n";
        let ok = to_pdf_with(&rinc::analyze(src), &Data(cell::Cell::new(0))).unwrap();
        let places: Vec<&str> = ok.warnings.iter().map(|d| &src[d.span.clone()]).collect();
        assert_eq!(places, ["\"🦀\""]);
    }

    #[test]
    fn a_character_no_font_has_in_a_files_categories_is_warned_of_at_its_path() {
        let chart = |x: &str, kind: &str| format!("@chart(\"crabs.csv\", {x})\n@{kind}(\"v\")\n@end(chart)\n");
        let warned = |src: &str| -> Vec<String> {
            let ok = to_pdf_with(&rinc::analyze(src), &Data(cell::Cell::new(0))).unwrap();
            ok.warnings.iter().map(|d| src[d.span.clone()].to_owned()).collect()
        };
        for src in [chart("x=\"m\"", "bar"), chart("category=\"m\"", "pie")] {
            assert_eq!(warned(&format!("Text.\n\n{src}")), ["\"crabs.csv\"", "\"crabs.csv\""], "{src}");
        }
        // A column that isn't drawn is no place for one: the text has it.
        assert_eq!(warned(&format!("{}\nA 🦀.\n", chart("x=\"n\"", "line"))), ["🦀"]);
    }

    #[test]
    fn charts_whose_data_cant_be_read_stop_the_export() {
        let src = "@chart(\"big.csv\", x=\"m\")\n@bar(\"v\")\n@end(chart)\n\n\
                   @chart(\"gone.csv\", x=\"m\")\n@bar(\"v\")\n@end(chart)\n\n\
                   @chart(\"sales.csv\", x=\"m\")\n@bar(\"revenue\")\n@end(chart)\n\n\
                   @chart(\"../out.csv\", x=\"m\")\n@bar(\"v\")\n@end(chart)\n";
        let data = Data(cell::Cell::new(0));
        let d = to_pdf_with(&rinc::analyze(src), &data).unwrap_err();
        let found: Vec<(&str, &str)> = d.iter().map(|d| (&src[d.span.clone()], d.message.as_str())).collect();
        assert_eq!(
            found,
            [
                ("\"big.csv\"", "`big.csv` is larger than 4 MiB, the most rinee reads"),
                ("\"gone.csv\"", "can't read the file `gone.csv`"),
                ("\"m\"", "`sales.csv` has no column `m`"),
                ("\"../out.csv\"", "a chart's data is a file in the document's folder"),
            ]
        );
        assert_eq!(data.0.get(), 3, "a file outside the document's folder isn't asked for");
    }

    #[test]
    fn figures_that_cant_be_read_or_drawn_stop_the_export() {
        struct Cat;
        impl PdfResources for Cat {
            fn image(&self, url: &str) -> Option<Vec<u8>> {
                (url == "cat.png").then(|| b"not an image".to_vec())
            }
        }
        let src = "@img(\"cat.png\")\n\n@img(\"dog.png\")\n";
        let d = to_pdf_with(&rinc::analyze(src), &Cat).unwrap_err();
        let found: Vec<(&str, &str)> = d.iter().map(|d| (&src[d.span.clone()], d.message.as_str())).collect();
        assert_eq!(
            found,
            [
                ("\"cat.png\"", "`cat.png` isn't a PNG or JPEG rinee can read"),
                ("\"dog.png\"", "can't read the image `dog.png`"),
            ]
        );
    }

    #[test]
    fn figures_the_check_refuses_are_not_read() {
        struct Asked(RefCell<Vec<String>>);
        impl PdfResources for Asked {
            fn image(&self, url: &str) -> Option<Vec<u8>> {
                self.0.borrow_mut().push(url.to_owned());
                None
            }
        }
        let asked = Asked(RefCell::default());
        let src = ["/dev/zero", "../x.png", "c:x.png", "d.gif", "https://e/e.png", "my f%20.png"]
            .map(|p| format!("@img(\"{p}\")\n\n"))
            .concat();
        let src = src.as_str();
        let d = to_pdf_with(&rinc::analyze(src), &asked).unwrap_err();
        assert_eq!(asked.0.into_inner(), ["my f%20.png"], "as written");
        let unread = d.iter().filter(|d| d.message.starts_with("can't read")).map(|d| &src[d.span.clone()]);
        assert_eq!(unread.collect::<Vec<_>>(), ["\"my f%20.png\""]);
    }

    #[test]
    fn figure_captions_keep_their_markup() {
        let caption = |src: &str| match lowered(src).blocks.last() {
            Some(B::Figure { caption, .. }) => caption.clone(),
            b => panic!("{b:?}"),
        };
        assert_eq!(caption("@img(\"a.png\")"), [t("Figure 1")]);
        assert_eq!(caption("@img(\"a.png\", caption=\"a *b*\")"), [t("Figure 1"), t(": "), t("a *b*")]);
        assert_eq!(
            caption("@img(\"a.png\", caption=@format(a *b*))"),
            [t("Figure 1"), t(": "), t("a "), I::Emph(vec![t("b")])]
        );
    }

    #[test]
    fn numbers_as_the_editor_does() {
        let src = "---\nnumbering: true\npaper: letter\n---\n# A\n\n## B {#b}\n\nSee @ref(b) and @ref(fig-cat).\n\n\
                   @img(\"cat.png\", caption=\"Cat\") {#fig-cat}\n\n@math() {#eq}\nx\n@end(math)\n\n@callout(theorem)\n@title(Big)\nIt holds.\n@end(callout)\n";
        let doc = lowered(src);
        assert_eq!(doc.paper, pdf::Paper::Letter);
        assert_eq!(doc.font_size, None);
        assert_eq!((doc.lang, lowered("---\nlang: vi\n---\n").lang), (None, Some("vi".into())));
        assert_eq!(lowered("---\nfontsize: 12pt\n---\n").font_size, Some(12.0));
        assert_eq!(lowered("---\nfontsize: 40\n---\n").font_size, None, "out of range");
        let blocks: Vec<&B> = doc.blocks.iter().filter(|b| !matches!(b, B::Anchor(_))).collect();
        let r = |target: &str, s: &str| I::Ref { target: target.into(), children: vec![t(s)] };
        assert_eq!(blocks[0], &B::Heading { level: 1, content: vec![t("1 "), t("A")] });
        assert_eq!(blocks[1], &B::Heading { level: 2, content: vec![t("1.1 "), t("B")] });
        assert_eq!(
            blocks[2],
            &B::Paragraph(vec![t("See "), r("b", "Section 1.1"), t(" and "), r("fig-cat", "Figure 1"), t(".")])
        );
        let figure = B::Figure {
            path: "cat.png".into(),
            image: None,
            width: None,
            height: None,
            caption: vec![t("Figure 1"), t(": "), t("Cat")],
        };
        assert_eq!(blocks[3], &figure);
        let x = pdf::Math::Atom { text: "x".into(), class: pdf::Class::Ordinary, variant: pdf::Variant::Italic };
        assert_eq!(blocks[4], &B::Math { formula: pdf::Formula::Set(x), number: Some("(1)".into()) });
        let B::Callout { heading, .. } = blocks[5] else { panic!("{:?}", blocks[5]) };
        assert_eq!(heading, &[t("Theorem 1"), t(" — "), t("Big")]);
    }

    #[test]
    fn callouts_take_the_editors_colors() {
        let doc = lowered(
            "@callout(important)\n@title(Read)\nText.\n@end(callout)\n\n@callout(details)\nMore.\n@end(callout)\n\n@callout(lemma)\nTrue.\n@end(callout)\n",
        );
        let callouts: Vec<_> = doc
            .blocks
            .iter()
            .filter_map(|b| match b {
                B::Callout { heading, bar, background, .. } => Some((heading.clone(), *bar, *background)),
                _ => None,
            })
            .collect();
        let purple = [124, 58, 237];
        let heading = vec![I::Color {
            rgba: [124, 58, 237, 255],
            background: false,
            children: vec![t("Important"), t(" — "), t("Read")],
        }];
        assert_eq!(callouts[0], (heading, purple, Some([246, 241, 254])), "7% of it on white behind");
        assert_eq!(
            callouts[1],
            (vec![t("Details")], [139, 148, 158], Some([246, 246, 247])),
            "its heading as the text"
        );
        assert_eq!(callouts[2], (vec![t("Lemma 1")], [153; 3], None), "a math environment stays gray");
    }

    #[test]
    fn footnotes_follow_the_text_in_the_order_it_refers_to_them() {
        let doc = lowered("[^b]: Second.\n\n[^a]: First.\n\nOne[^a] two[^b] none[^c].\n");
        assert_eq!(
            doc.blocks,
            [B::Paragraph(vec![t("One"), I::Note(1), t(" two"), I::Note(2), t(" none"), t("[^c]"), t(".")])]
        );
        assert_eq!(doc.notes, [vec![B::Paragraph(vec![t("First.")])], vec![B::Paragraph(vec![t("Second.")])]]);
    }

    #[test]
    fn the_front_matter_heads_the_pdf() {
        let doc = lowered("---\ntitle: Plan\nauthor: Me\n---\nText\n");
        assert_eq!(
            (doc.title.as_deref(), doc.author.as_deref(), doc.paper),
            (Some("Plan"), Some("Me"), pdf::Paper::A4)
        );
        assert!(to_pdf(&rinc::analyze("# Hi\n")).unwrap().pdf.starts_with(b"%PDF"));
    }

    #[test]
    fn the_front_matters_font_sets_the_text_or_says_why_not() {
        struct Mono;
        impl PdfResources for Mono {
            fn font(&self, family: &str) -> Option<pdf::Family> {
                let data = std::sync::Arc::new(include_bytes!("../../rinpdf/fonts/NotoSansMono-Regular.ttf").to_vec());
                pdf::Family::find(family, [data])
            }
        }
        let pdf = |src: &str| to_pdf_with(&rinc::analyze(src), &Mono);
        assert!(pdf("---\nfont: STIX Two Text\n---\nHi\n").is_ok(), "bundled");
        let mono = String::from_utf8_lossy(&pdf("---\nfont: Noto Sans Mono\n---\nHi\n").unwrap().pdf).into_owned();
        assert!(mono.contains("+NotoSansMono-Regular") && !mono.contains("STIXTwoText-Regular"));
        let error = |src: &str| {
            let d = pdf(src).unwrap_err();
            assert_eq!(d.len(), 1, "{d:?}");
            assert!(d[0].is_error());
            (src[d[0].span.clone()].to_owned(), d[0].message.clone())
        };
        assert_eq!(
            error("---\nfont: Noto Sans Mono\n---\n# Hi\n"),
            ("Noto Sans Mono".into(), "The font “Noto Sans Mono” has no bold face, which the document uses.".into())
        );
        assert_eq!(
            error("---\nfont: Garamond\n---\nHi\n"),
            ("Garamond".into(), "The font “Garamond” is neither in the document's fonts folder nor installed.".into())
        );
    }

    #[test]
    fn errors_stop_the_export_and_warnings_come_with_it() {
        let d = to_pdf(&rinc::analyze("Text $x + (y$.\n")).unwrap_err();
        assert!(d.iter().any(Diagnostic::is_error), "{d:?}");
        let ok = to_pdf(&rinc::analyze("Text $@(x)$.\n")).unwrap();
        assert!(ok.pdf.starts_with(b"%PDF"));
        assert_eq!(ok.warnings.len(), 1, "{:?}", ok.warnings);
        assert!(!ok.warnings[0].is_error());
    }

    #[test]
    fn citations_link_to_their_entry_in_the_list() {
        let src = "@source(a, type=book, title=\"A\")\n@source(b, type=book, title=\"B\")\n\n\
                   As @cite(b; a) shows.\n\n@references()";
        let doc = lowered(src);
        let B::Paragraph(p) = &doc.blocks[0] else { panic!("{:?}", doc.blocks) };
        assert_eq!(p[1], I::Ref { target: "@b".into(), children: vec![t("[1], [2]")] });
        let B::List { items, .. } = &doc.blocks[1] else { panic!("{:?}", doc.blocks) };
        let labels: Vec<&str> = items.iter().map(|(l, _)| l.as_str()).collect();
        assert_eq!(labels, ["[1]", "[2]"]);
        assert_eq!(items[0].1[0], B::Anchor("@b".into()));
        assert_eq!(items[0].1[1], B::Paragraph(vec![I::Emph(vec![t("B")]), t(".")]));
        assert!(to_pdf(&rinc::analyze(src)).is_ok());
    }

    #[test]
    fn a_character_no_font_has_is_a_warning_where_it_first_is() {
        let src = "---\ntitle: Crabs\n---\n\nA `🦀` crab, $\"ب\"$ and 🦀.\n\n@code()\nب 🦀\n@end(code)\n";
        let ok = to_pdf(&rinc::analyze(src)).unwrap();
        let places: Vec<(&str, String)> =
            ok.warnings.iter().map(|d| (&src[d.span.clone()], d.message.clone())).collect();
        assert_eq!(
            places,
            [
                ("🦀", "no font has “🦀” (U+1F980); the PDF shows a box".to_owned()),
                ("ب", "no font has “ب” (U+0628); the PDF shows a box".to_owned()),
            ]
        );
        assert!(ok.warnings.iter().all(|d| !d.is_error()));
        assert!(to_pdf(&rinc::analyze("Tiếng Việt, Ελληνικά, 日本語")).unwrap().warnings.is_empty());
    }
}
