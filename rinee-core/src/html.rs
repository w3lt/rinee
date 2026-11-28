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
//! (rendered math, images, tables). Widgets are `contenteditable=false` and
//! carry `data-ws`/`data-we`: the source range they stand for.

use std::fmt::Write as _;
use std::ops::Range;

use crate::ast::*;

/// Renderings the view gets from outside the core (the host renders math
/// with Typst and loads images from disk).
pub trait Resources {
    /// SVG markup for a formula, if already available.
    fn math_svg(&self, _math: &str, _display: bool) -> Option<String> {
        None
    }

    /// Why a formula failed to render, if it did.
    fn math_error(&self, _math: &str, _display: bool) -> Option<String> {
        None
    }

    /// SVG markup for a Mermaid diagram, if already available.
    fn diagram_svg(&self, _code: &str) -> Option<String> {
        None
    }

    /// Why a diagram failed to draw, if it did.
    fn diagram_error(&self, _code: &str) -> Option<String> {
        None
    }

    /// Why an image failed to load, if it did.
    fn image_error(&self, _url: &str) -> Option<String> {
        None
    }

    /// A URL the webview can load for an image path, if available.
    fn image_src(&self, _url: &str) -> Option<String> {
        None
    }

    /// What `@label` refers to.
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
    /// A citation the bibliography has no entry for.
    Uncited,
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
    let mut r = Renderer { src, doc, base: piece.span.start, sel, res, out: String::new(), html_lists: 0 };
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
    /// The whole document, which a table of contents lists.
    doc: &'a Document,
    base: usize,
    sel: Range<usize>,
    res: &'a dyn Resources,
    out: String,
    /// How many HTML lists the one drawn is in, to indent its items.
    html_lists: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Gap {
    /// Syntax, hidden unless the parent is active; newlines stay visible.
    Marker,
    /// Syntax including any newlines (whole fence lines).
    MarkerLines,
    /// Visible text (indentation, newlines).
    Plain,
    /// Between HTML tags: all hidden but a newline ending a line with
    /// text, so lines of tags alone and indentation take no room.
    Html,
}

impl Renderer<'_> {
    fn active(&self, span: &Span) -> bool {
        self.sel.start <= span.end && self.sel.end >= span.start
    }

    fn on(&self, span: &Span) -> &'static str {
        if self.active(span) { " on" } else { "" }
    }

    fn rel(&self, pos: usize) -> usize {
        pos - self.base
    }

    fn run(&mut self, span: Span, class: &str) {
        if span.is_empty() {
            return;
        }
        let text = escape(&self.src[span.clone()]);
        let o = self.rel(span.start);
        if class.is_empty() {
            let _ = write!(self.out, "<span data-o=\"{o}\">{text}</span>");
        } else {
            let _ = write!(self.out, "<span class=\"{class}\" data-o=\"{o}\">{text}</span>");
        }
    }

    /// Code in a `class` wrapper, one run per highlighted token.
    /// Code at `span`, highlighted as `lang`. In a quote or list, each line
    /// after the first starts with the container's `> ` or indentation, as
    /// the first does before `span`: that is syntax, hidden as such, and
    /// read as spaces when highlighting.
    fn code(&mut self, span: Span, lang: &str, class: &str) {
        if span.is_empty() {
            return;
        }
        let line = self.src[..span.start].rfind('\n').map_or(0, |n| n + 1);
        let inset = &self.src.as_bytes()[line..span.start];
        let mut text = self.src[span.clone()].to_owned();
        let mut hidden = Vec::new();
        if !inset.is_empty() {
            let bytes = self.src.as_bytes();
            for (i, _) in self.src[span.clone()].match_indices('\n') {
                let start = span.start + i + 1;
                let n = inset.iter().zip(&bytes[start..span.end]).take_while(|(a, b)| a == b && a.is_ascii()).count();
                if n > 0 {
                    text.replace_range(start - span.start..start - span.start + n, &" ".repeat(n));
                    hidden.push(start..start + n);
                }
            }
        }
        let _ = write!(self.out, "<span class=\"{class}\">");
        let mut pos = span.start;
        let mut runs = Vec::new();
        for (r, token) in crate::highlight::highlight(lang, &text) {
            let r = span.start + r.start..span.start + r.end;
            runs.push((pos..r.start, ""));
            pos = r.end;
            runs.push((r, token.class()));
        }
        runs.push((pos..span.end, ""));
        for (r, class) in runs {
            let mut pos = r.start;
            for h in hidden.iter().filter(|h| h.start < r.end && h.end > r.start) {
                self.run(pos..h.start.max(pos), class);
                pos = h.end.min(r.end);
                self.run(h.start.max(r.start)..pos, "mk");
            }
            self.run(pos..r.end, class);
        }
        self.out.push_str("</span>");
    }

    fn gap(&mut self, span: Span, kind: Gap) {
        match kind {
            Gap::Plain => self.run(span, ""),
            Gap::MarkerLines => self.run(span, "mk"),
            Gap::Html => {
                let mut start = span.start;
                for (i, c) in self.src[span.clone()].char_indices() {
                    let nl = span.start + i;
                    let line = &self.src[self.src[..nl].rfind('\n').map_or(0, |p| p + 1)..nl];
                    if c == '\n' && !tags_only(line) {
                        self.run(start..nl, "mk");
                        self.run(nl..nl + 1, "");
                        start = nl + 1;
                    }
                }
                self.run(start..span.end, "mk");
            }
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

    fn widget_open(&mut self, tag: &str, class: &str, span: &Span) {
        let _ = write!(
            self.out,
            "<{tag} class=\"w {class}\" contenteditable=\"false\" data-ws=\"{}\" data-we=\"{}\">",
            self.rel(span.start),
            self.rel(span.end)
        );
    }

    /// A `[TOC]` line, away from the caret: the headings, numbered, each
    /// marked with its place among them (`data-toc`) for a click to reach.
    fn contents(&mut self, span: &Span) {
        self.widget_open("span", "toc", span);
        let title = crate::locale::of(self.doc).outline;
        let _ = write!(self.out, "<span class=\"toc-title\">{}</span>", escape(title));
        let headings: Vec<(usize, u8, String)> = (self.doc.blocks.iter())
            .filter_map(|b| match &b.kind {
                BlockKind::Heading { level, content, .. } => Some((b.span.start, *level, plain_text(content))),
                _ => None,
            })
            .collect();
        let top = headings.iter().map(|h| h.1).min().unwrap_or(1);
        for (k, (start, level, title)) in headings.iter().enumerate() {
            let number = self.res.number(*start).map(|n| format!("{} ", escape(&n))).unwrap_or_default();
            let indent = f32::from(level - top) * 1.2;
            let _ = write!(
                self.out,
                "<span class=\"toc-item\" data-toc=\"{k}\" style=\"padding-left:{indent}em\">{number}{}</span>",
                escape(title)
            );
        }
        if headings.is_empty() {
            self.out.push_str("<span class=\"toc-empty\">Headings appear here.</span>");
        }
        self.out.push_str("</span>");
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
            BlockKind::Figure { .. } => "figure".to_owned(),
            BlockKind::CodeBlock { .. } => "code".to_owned(),
            BlockKind::MathBlock { .. } => "mathblock".to_owned(),
            BlockKind::Quote(_) => "quote".to_owned(),
            BlockKind::Aligned { .. } => "aligned".to_owned(),
            BlockKind::List(l) => if l.ordered { "list ol" } else { "list ul" }.to_owned(),
            BlockKind::DefList(_) => "dl".to_owned(),
            BlockKind::Table(_) => "table".to_owned(),
            BlockKind::Container { kind, .. } => {
                format!("{} {}", if kind.is_callout() { "callout" } else { "env" }, kind.name())
            }
            BlockKind::FootnoteDef { .. } => "fndef".to_owned(),
            BlockKind::ThematicBreak => "hr".to_owned(),
            BlockKind::PageBreak => "pagebreak".to_owned(),
            BlockKind::Contents => "toc".to_owned(),
            BlockKind::LinkDef { .. } => "linkdef".to_owned(),
            BlockKind::Comment => "comment".to_owned(),
        };
        let num = self.res.number(b.span.start);
        let extra = match (&b.kind, &num) {
            (BlockKind::Heading { .. } | BlockKind::MathBlock { .. }, Some(n)) => {
                format!(" data-num=\"{}\"", escape(n))
            }
            (BlockKind::Figure { image, .. }, Some(n)) => match &image.kind {
                InlineKind::Image { alt, .. } if !alt.trim().is_empty() => {
                    format!(" data-cap=\"{}: {}\"", escape(n), escape(alt.trim()))
                }
                _ => String::new(),
            },
            _ => String::new(),
        };
        let extra = match &b.kind {
            BlockKind::Aligned { align, .. } | BlockKind::Heading { align, .. } if *align != Align::None => {
                format!("{extra} style=\"text-align:{}\"", align.name())
            }
            _ => extra,
        };
        // Code and math are not prose to spell-check.
        let spell = match b.kind {
            BlockKind::CodeBlock { .. } | BlockKind::MathBlock { .. } => " spellcheck=\"false\"",
            _ => "",
        };
        let _ = write!(self.out, "<{tag} class=\"{base} {class}{}\"{extra}{spell}>", self.on(&b.span));
        match &b.kind {
            // A setext heading's underline, a line of its own, is hidden
            // with the break before it.
            BlockKind::Heading { content: inl, .. }
                if let Some(under) =
                    inl.last().and_then(|i| self.src[i.span.end..b.span.end].find('\n').map(|n| i.span.end + n)) =>
            {
                self.inlines(inl, b.span.start..under, Gap::Marker);
                self.gap(under..b.span.end, Gap::MarkerLines);
            }
            BlockKind::Paragraph(inl) | BlockKind::Heading { content: inl, .. } => {
                self.inlines(inl, b.span.clone(), Gap::Marker);
            }
            BlockKind::Figure { image, .. } => self.inlines(std::slice::from_ref(image), b.span.clone(), Gap::Marker),
            // A diagram, drawn away from the caret; one that can't be drawn
            // stays code, marked, the reason its tooltip.
            BlockKind::CodeBlock { code_span, lang, code } => {
                let diagram = crate::diagram::is_diagram(lang);
                match (diagram && !self.active(&b.span)).then(|| self.res.diagram_svg(code)).flatten() {
                    Some(svg) => {
                        self.widget_open("span", "diagram", &b.span);
                        self.out.push_str(&svg);
                        self.out.push_str("</span>");
                    }
                    None => {
                        let error = diagram.then(|| self.res.diagram_error(code)).flatten();
                        if let Some(e) = &error {
                            let _ = write!(self.out, "<span class=\"math-error\" title=\"{}\">", escape(e));
                        }
                        self.gap(b.span.start..code_span.start, Gap::MarkerLines);
                        let class =
                            if lang.is_empty() { "src".to_owned() } else { format!("src lang-{}", attr_token(lang)) };
                        self.code(code_span.clone(), lang, &class);
                        self.gap(code_span.end..b.span.end, Gap::MarkerLines);
                        if error.is_some() {
                            self.out.push_str("</span>");
                        }
                    }
                }
            }
            BlockKind::MathBlock { math, .. } => {
                let svg = (!self.active(&b.span)).then(|| self.res.math_svg(math, true)).flatten();
                match svg {
                    Some(svg) => {
                        self.widget_open("span", "math display", &b.span);
                        self.out.push_str(&svg);
                        self.out.push_str("</span>");
                    }
                    None => match (!self.active(&b.span)).then(|| self.res.math_error(math, true)).flatten() {
                        Some(error) => {
                            let _ = write!(self.out, "<span class=\"math-error\" title=\"{}\">", escape(&error));
                            self.run(b.span.clone(), "src");
                            self.out.push_str("</span>");
                        }
                        None => self.run(b.span.clone(), "src"),
                    },
                }
            }
            // Written with tags, its tag lines hidden, as an aligned block's.
            BlockKind::Quote(blocks) if self.src[b.span.clone()].trim_start().starts_with('<') => {
                let first = blocks.first().map_or(b.span.end, |f| f.span.start);
                let last = blocks.last().map_or(first, |l| l.span.end);
                self.gap(b.span.start..first, Gap::MarkerLines);
                self.blocks(blocks, first..last, Gap::Plain);
                self.gap(last..b.span.end, Gap::MarkerLines);
            }
            BlockKind::Quote(blocks) => self.blocks(blocks, b.span.clone(), Gap::Marker),
            // Its tags, on lines of their own or around the text, are markers.
            BlockKind::Aligned { blocks, .. } => {
                let first = blocks.first().map_or(b.span.end, |f| f.span.start);
                let last = blocks.last().map_or(first, |l| l.span.end);
                self.gap(b.span.start..first, Gap::MarkerLines);
                self.blocks(blocks, first..last, Gap::Plain);
                self.gap(last..b.span.end, Gap::MarkerLines);
            }
            // Written with tags: those hidden, each item's drawn as a
            // bullet or its number.
            BlockKind::List(l) if self.src[b.span.clone()].trim_start().starts_with('<') => {
                let mut pos = b.span.start;
                self.html_lists += 1;
                for (n, item) in l.items.iter().enumerate() {
                    self.gap(pos..item.span.start, Gap::Html);
                    let mark = if l.ordered { format!("{}.", l.start + n as u64) } else { "•".to_owned() };
                    self.list_item(item, l.ordered, Some(&mark));
                    pos = item.span.end;
                }
                self.html_lists -= 1;
                self.gap(pos..b.span.end, Gap::Html);
            }
            BlockKind::List(l) => {
                let mut pos = b.span.start;
                for item in &l.items {
                    self.gap(pos..item.span.start, Gap::Plain);
                    self.list_item(item, l.ordered, None);
                    pos = item.span.end;
                }
                self.gap(pos..b.span.end, Gap::Plain);
            }
            // Written with tags: those hidden.
            BlockKind::DefList(items) if self.src[b.span.clone()].trim_start().starts_with('<') => {
                let mut pos = b.span.start;
                for it in items {
                    self.gap(pos..it.term.span.start, Gap::Marker);
                    self.block(&it.term, false);
                    pos = it.term.span.end;
                    for d in &it.defs {
                        self.gap(pos..d.span.start, Gap::Marker);
                        let _ = write!(self.out, "<span class=\"dd{}\">", self.on(&d.span));
                        self.run(d.marker.clone(), "mk");
                        self.blocks(&d.blocks, d.marker.end..d.span.end, Gap::Plain);
                        self.out.push_str("</span>");
                        pos = d.span.end;
                    }
                }
                self.gap(pos..b.span.end, Gap::MarkerLines);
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
            BlockKind::Table(t) => {
                if self.active(&b.span) {
                    self.run(b.span.clone(), "src");
                } else {
                    self.table(t, &b.span, num.as_deref());
                }
            }
            BlockKind::Container { kind, title, blocks, fence, .. } => {
                self.container(*kind, title, blocks, &b.span, num.as_deref(), *fence)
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
            BlockKind::Contents if self.active(&b.span) => self.run(b.span.clone(), ""),
            BlockKind::Contents => self.contents(&b.span),
            BlockKind::LinkDef { .. } | BlockKind::Comment => self.run(b.span.clone(), ""),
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

    /// An item, its marker drawn as `tag_mark` when that is an `<li>`.
    fn list_item(&mut self, item: &ListItem, ordered: bool, tag_mark: Option<&str>) {
        let _ = write!(self.out, "<span class=\"li{}\">", self.on(&item.span));
        if let Some(mark) = tag_mark {
            let text = escape(&self.src[item.marker.clone()]);
            let o = self.rel(item.marker.start);
            // Indented by how deep it is, its source's spaces hidden (in
            // rem: away from the caret the marker's own font size is 0).
            let indent = 1.5 * (self.html_lists - 1) as f32;
            let _ = write!(
                self.out,
                "<span class=\"lm tag\" style=\"margin-left:calc({indent}rem * var(--zoom, 1))\" data-mark=\"{}\" data-o=\"{o}\">{text}</span>",
                escape(mark)
            );
            self.blocks(&item.blocks, item.marker.end..item.span.end, Gap::Html);
            self.out.push_str("</span>");
            return;
        }
        let class = match item.task {
            Some(true) => "lm task done",
            Some(false) => "lm task",
            None if ordered => "lm num",
            None => "lm bullet",
        };
        self.run(item.marker.clone(), class);
        self.blocks(&item.blocks, item.marker.end..item.span.end, Gap::Plain);
        self.out.push_str("</span>");
    }

    /// A `:::` container, or an `alert` (`> [!NOTE]`), whose lines' `>`
    /// are markers as in a quote and which has no closing line, or a
    /// `<details>`, headed by its summary.
    fn container(
        &mut self,
        kind: ContainerKind,
        title: &[Inline],
        blocks: &[Block],
        span: &Span,
        num: Option<&str>,
        fence: Fence,
    ) {
        let line_end = |p: usize| self.src[p..span.end].find('\n').map_or(span.end, |q| p + q);
        // The head: the first line, or a `<details>`' summary line too.
        let (head_start, open_end) = match (fence, title.first(), title.last()) {
            (Fence::Details, Some(first), Some(last)) => {
                (self.src[..first.span.start].rfind('\n').map_or(0, |q| q + 1).max(span.start), line_end(last.span.end))
            }
            _ => (span.start, line_end(span.start)),
        };
        // The closing `:::` or `</details>` line, with the newline before it.
        let close_start = self.src[span.start..span.end]
            .rfind('\n')
            .map(|p| span.start + p)
            .filter(|&p| {
                let last = self.src[p + 1..span.end].trim();
                p >= open_end
                    && match fence {
                        Fence::Colons => last.len() >= 3 && last.bytes().all(|c| c == b':'),
                        // An alert ends with its last line.
                        Fence::Alert => false,
                        Fence::Details => last.eq_ignore_ascii_case("</details>"),
                    }
            })
            .unwrap_or(span.end);
        let name = escape(num.unwrap_or(kind.display_name()));
        let _ = write!(
            self.out,
            "<span class=\"chead{}\" data-name=\"{name}\">",
            if title.is_empty() { " untitled" } else { "" }
        );
        self.gap(span.start..head_start, Gap::MarkerLines);
        self.inlines(title, head_start..open_end, Gap::Marker);
        self.out.push_str("</span>");
        let body_end = blocks.last().map_or(open_end, |b| b.span.end).max(open_end).min(close_start);
        let body = if fence == Fence::Alert { Gap::Marker } else { Gap::Plain };
        self.blocks(blocks, open_end..body_end, body);
        self.gap(body_end..close_start, body);
        self.gap(close_start..span.end, Gap::MarkerLines);
    }

    fn table(&mut self, t: &Table, span: &Span, num: Option<&str>) {
        self.widget_open("span", "table", span);
        self.out.push_str("<table>");
        let mut rows: Vec<&[Cell]> = vec![&t.header];
        rows.extend(t.rows.iter().map(Vec::as_slice));
        for (r, row) in rows.iter().enumerate() {
            self.out.push_str("<tr>");
            for (c, cell) in row.iter().enumerate() {
                if cell.merge != Merge::None {
                    continue;
                }
                let colspan = 1 + row[c + 1..].iter().take_while(|x| x.merge == Merge::Left).count();
                let rowspan =
                    1 + rows[r + 1..].iter().take_while(|row| row.get(c).is_some_and(|x| x.merge == Merge::Up)).count();
                let tag = if r == 0 && !t.headless { "th" } else { "td" };
                let _ = write!(self.out, "<{tag}");
                if colspan > 1 {
                    let _ = write!(self.out, " colspan=\"{colspan}\"");
                }
                if rowspan > 1 && r > 0 {
                    let _ = write!(self.out, " rowspan=\"{rowspan}\"");
                }
                let align = match t.aligns.get(c) {
                    Some(Align::Center) => "center",
                    Some(Align::Right) => "right",
                    _ => "left",
                };
                let _ = write!(self.out, " style=\"text-align:{align}\">");
                self.inlines(&cell.content, cell.span.clone(), Gap::Marker);
                let _ = write!(self.out, "</{tag}>");
            }
            self.out.push_str("</tr>");
        }
        self.out.push_str("</table>");
        if let Some(cap) = &t.caption {
            match num {
                Some(n) => {
                    let _ = write!(self.out, "<span class=\"caption\" data-num=\"{}\">", escape(n));
                }
                None => self.out.push_str("<span class=\"caption\">"),
            }
            let cap_span = cap.first().map_or(0..0, |f| f.span.start..cap.last().unwrap().span.end);
            self.inlines(cap, cap_span, Gap::Marker);
            self.out.push_str("</span>");
        }
        self.out.push_str("</span>");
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
            // An entity: its character, away from the caret.
            InlineKind::Text(t) if t.len() != span.len() => {
                let _ = write!(self.out, "<span class=\"i ent{}\" data-char=\"{}\">", self.on(&span), escape(t));
                self.run(span, "mk");
                self.out.push_str("</span>");
            }
            // Between two pieces of text on one line (an HTML item's text
            // and what was typed after its `</li>`), the break is part of
            // the tag between: hidden with it, a space as exports have.
            InlineKind::SoftBreak if &self.src[span.clone()] != "\n" => {
                let _ = write!(self.out, "<span class=\"i ent{}\" data-char=\" \">", self.on(&span));
                self.run(span, "mk");
                self.out.push_str("</span>");
            }
            InlineKind::Text(_) | InlineKind::SoftBreak => self.run(span, ""),
            // The shortcode by the caret, else the emoji (drawn from the
            // attribute, the source kept in the view).
            InlineKind::Emoji(e) => {
                let _ = write!(self.out, "<span class=\"i emoji{}\" data-emoji=\"{}\">", self.on(&span), escape(e));
                self.run(span, "mk");
                self.out.push_str("</span>");
            }
            // Its tag, a marker away from the caret.
            InlineKind::Anchor(_) | InlineKind::Tag => {
                let _ = write!(self.out, "<span class=\"i anchor{}\">", self.on(&span));
                self.run(span, "mk");
                self.out.push_str("</span>");
            }
            InlineKind::Comment => {
                self.out.push_str("<span class=\"i comment\">");
                self.run(span, "");
                self.out.push_str("</span>");
            }
            InlineKind::Escape(_) => {
                let _ = write!(self.out, "<span class=\"i esc{}\">", self.on(&span));
                self.run(span.start..span.start + 1, "mk");
                self.run(span.start + 1..span.end, "");
                self.out.push_str("</span>");
            }
            // `<br>`: the tag, a line break where the caret is away.
            InlineKind::HardBreak if !self.src[span.clone()].ends_with('\n') => {
                let _ = write!(self.out, "<span class=\"i hb tag{}\">", self.on(&span));
                self.run(span, "mk");
                self.out.push_str("</span>");
            }
            InlineKind::HardBreak => {
                let _ = write!(self.out, "<span class=\"i hb{}\">", self.on(&span));
                self.run(span.start..span.end - 1, "mk");
                self.run(span.end - 1..span.end, "");
                self.out.push_str("</span>");
            }
            InlineKind::Code { content, code } => {
                let _ = write!(self.out, "<code class=\"i{}\" spellcheck=\"false\">", self.on(&span));
                self.run(span.start..content.start, "mk");
                // `<code>&lt;div&gt;</code>`: `<div>`, away from the caret.
                if self.src[span.clone()].starts_with('<') && *code != self.src[content.clone()] {
                    let _ = write!(self.out, "<span class=\"i ent{}\" data-char=\"{}\">", self.on(&span), escape(code));
                    self.run(content.clone(), "mk");
                    self.out.push_str("</span>");
                } else if *code != self.src[content.clone()] && *code == self.src[content.clone()].replace("\\|", "|") {
                    // A table's `\|`: its backslash a marker.
                    let mut at = content.start;
                    for (i, _) in self.src[content.clone()].match_indices("\\|") {
                        self.run(at..content.start + i, "");
                        self.run(content.start + i..content.start + i + 1, "mk");
                        at = content.start + i + 1;
                    }
                    self.run(at..content.end, "");
                } else {
                    self.run(content.clone(), "");
                }
                self.run(content.end..span.end, "mk");
                self.out.push_str("</code>");
            }
            InlineKind::Math { math, content } => {
                let svg = (!self.active(&span)).then(|| self.res.math_svg(math, false)).flatten();
                if let Some(svg) = svg {
                    self.widget_open("span", "math", &span);
                    self.out.push_str(&svg);
                    self.out.push_str("</span>");
                } else if let Some(error) = (!self.active(&span)).then(|| self.res.math_error(math, false)).flatten() {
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
            InlineKind::Underline(_) => self.element("u", "", i, ""),
            InlineKind::Kbd(_) => self.element("kbd", "", i, ""),
            InlineKind::Sub(_) => self.element("sub", "", i, ""),
            InlineKind::Sup(_) => self.element("sup", "", i, ""),
            InlineKind::Color { color, background, .. } => {
                // An opaque background brings its own text color, to read on
                // it in either theme.
                let style = if *background {
                    let text = color.text_on().map_or(String::new(), |c| format!(";color:{c}"));
                    format!(" style=\"background-color:{}{text}\"", color.to_hex())
                } else {
                    format!(" style=\"color:{}\"", color.to_hex())
                };
                self.element("span", "color", i, &style);
            }
            InlineKind::Link { url, title, .. } => {
                let missing = url.strip_prefix('#').is_some_and(|a| !self.res.has_anchor(a));
                let (class, title) = if missing {
                    ("link missing", format!(" title=\"No heading named {}\"", escape(url)))
                } else {
                    // Its own title, as a browser shows it.
                    ("link", title.as_ref().map(|t| format!(" title=\"{}\"", escape(t))).unwrap_or_default())
                };
                let extra = format!(" data-href=\"{}\"{title}", escape(url));
                self.element("span", class, i, &extra);
            }
            InlineKind::Image { url, alt, title, attrs, .. } => {
                let src = (!self.active(&span)).then(|| self.res.image_src(url)).flatten();
                if let Some(src) = src {
                    self.widget_open("span", "img", &span);
                    let style = attrs
                        .iter()
                        .find(|(k, _)| k == "width")
                        .and_then(|(_, v)| css_length(v))
                        .map(|w| format!(" style=\"width:{w}\""))
                        .unwrap_or_default();
                    let title = title.as_ref().map(|t| format!(" title=\"{}\"", escape(t))).unwrap_or_default();
                    let _ = write!(self.out, "<img src=\"{}\" alt=\"{}\"{title}{style}>", escape(&src), escape(alt));
                    self.out.push_str("</span>");
                } else {
                    // Away from the caret, one that failed to load says why.
                    match (!self.active(&span)).then(|| self.res.image_error(url)).flatten() {
                        Some(error) => {
                            let _ =
                                write!(self.out, "<span class=\"i imgsrc image-error\" title=\"{}\">", escape(&error));
                        }
                        None => {
                            let _ = write!(self.out, "<span class=\"i imgsrc{}\">", self.on(&span));
                        }
                    }
                    self.run(span, "");
                    self.out.push_str("</span>");
                }
            }
            InlineKind::Ref(label) => match self.res.reference(label) {
                RefTarget::Unknown => self.run(span, "ref"),
                missing @ (RefTarget::Missing | RefTarget::Uncited) => {
                    let why = if missing == RefTarget::Missing { "No such label" } else { "Not in the bibliography" };
                    let _ = write!(self.out, "<span class=\"i ref missing{}\" title=\"{why}\">", self.on(&span));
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
            InlineKind::FootnoteRef(id) | InlineKind::Note { id, .. } => match self.res.footnote(id) {
                NoteTarget::Missing => {
                    let _ = write!(
                        self.out,
                        "<span class=\"i fnref missing{}\" title=\"No such footnote\">",
                        self.on(&span)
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

/// Whether `line` holds only HTML tags (or nothing).
fn tags_only(line: &str) -> bool {
    let mut rest = line.trim();
    while let Some(after) = rest.strip_prefix('<') {
        let Some(end) = after.find('>') else { return false };
        rest = after[end + 1..].trim_start();
    }
    rest.is_empty()
}

/// A CSS length for a user width (`60%`, `300px`, `5cm`, or a bare number of
/// pixels); `None` if invalid.
pub(crate) fn css_length(v: &str) -> Option<String> {
    let v = v.trim();
    for unit in ["%", "px", "cm", "mm", "pt", "in", "em"] {
        if let Some(n) = v.strip_suffix(unit)
            && n.trim().parse::<f64>().is_ok_and(|n| n.is_finite() && n >= 0.0)
        {
            return Some(format!("{}{unit}", n.trim()));
        }
    }
    v.parse::<f64>().ok().filter(|n| n.is_finite() && *n >= 0.0).map(|n| format!("{n}px"))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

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

    /// Checks that runs and widgets tile every view block exactly.
    fn assert_tiles(src: &str, sel: Range<usize>, res: &dyn Resources) {
        let doc = parse(src);
        let view = render(src, &doc, sel.clone(), res);
        let mut covered = vec![0u8; src.len()];
        for vb in &view {
            let (runs, widgets) = runs(&vb.html);
            let mut pieces: Vec<(usize, usize)> =
                runs.iter().map(|(o, t)| (vb.span.start + o, vb.span.start + o + t.len())).collect();
            for (o, t) in &runs {
                let s = vb.span.start + o;
                assert_eq!(&src[s..s + t.len()], t, "run text mismatch in {:?}", vb.html);
            }
            pieces.extend(widgets.iter().map(|(s, e)| (vb.span.start + s, vb.span.start + e)));
            pieces.sort();
            let mut pos = vb.span.start;
            for (s, e) in pieces {
                assert_eq!(s, pos, "gap or overlap at {pos} in {:?} (sel {sel:?})\n{}", src, vb.html);
                pos = e;
            }
            assert_eq!(pos, vb.span.end, "block not fully covered: {:?}\n{}", src, vb.html);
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

    const SAMPLE: &str = "---\ntitle: T\n---\n# Head {#h}\n\nText *em* **st** ~~s~~ ==m== H~2~O x^2^ `c` $x^2$ {red}r{/} [l](u) ![a](i.png){width=50%} @h [^1] \\* end  \nbreak\n\n\n> quote\n> more\n\n- a\n  - b\n- [x] t\n\n1. one\n\n| a | b |\n|---|--:|\n| 1 | < |\n: cap\n\n::: note Title\nInside\n\nTwo\n:::\n\n::: proof\nP\n:::\n\n```rs\ncode\n```\n\n$$\ny\n$$ {#eq}\n\n---\n\n[^1]: Foot\n";

    struct All;
    impl Resources for All {
        fn has_anchor(&self, anchor: &str) -> bool {
            anchor == "plan"
        }
        fn math_svg(&self, _: &str, _: bool) -> Option<String> {
            Some("<svg></svg>".into())
        }
        fn image_src(&self, url: &str) -> Option<String> {
            Some(format!("asset://{url}"))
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
                "nobib" => RefTarget::Uncited,
                _ => RefTarget::Missing,
            }
        }
    }

    #[test]
    fn backgrounds_bring_a_readable_text_color() {
        let html =
            |src: &str| render(src, &parse(src), 0..0, &NoResources).into_iter().map(|v| v.html).collect::<String>();
        assert!(html("a {bg:#d4f7d4}b{/}").contains("background-color:#d4f7d4;color:#1f2328\""));
        assert!(html("a {bg:navy}b{/}").contains("background-color:#000080;color:#f6f8fa\""));
        assert!(html("a {bg:#ffff0033}b{/}").contains("background-color:#ffff0033\""));
    }

    #[test]
    fn code_and_math_are_not_spell_checked() {
        let src = "Prose `code` and $x$.\n\n```\nfn\n```\n\n$$ y $$\n\nMore prose.";
        let view = render(src, &parse(src), src.len()..src.len(), &NoResources);
        let off = |text: &str| {
            let b = view.iter().find(|b| b.html.contains(text)).unwrap();
            b.html.matches("spellcheck=\"false\"").count()
        };
        assert_eq!((off("Prose"), off("fn"), off(" y "), off("More")), (2, 1, 1, 0));
    }

    #[test]
    fn failed_formulas_say_why() {
        struct Broken;
        impl Resources for Broken {
            fn math_error(&self, math: &str, _: bool) -> Option<String> {
                Some(format!("bad <{math}>"))
            }
            fn image_error(&self, url: &str) -> Option<String> {
                Some(format!("{url} was not found"))
            }
        }
        let src = "See $\\alpha$ here.\n\n$$ \\beta $$";
        let html: String =
            render(src, &parse(src), src.len()..src.len(), &Broken).into_iter().map(|b| b.html).collect();
        assert!(html.contains("class=\"i mathsrc math-error\" title=\"bad &lt;\\alpha&gt;\""), "{html}");
        // The block holding the caret is being edited: no complaint yet.
        assert!(!html.contains("\\beta&gt;"), "{html}");
        let html: String = render(src, &parse(src), 0..0, &Broken).into_iter().map(|b| b.html).collect();
        assert!(html.contains("<span class=\"math-error\" title=\"bad &lt;\\beta&gt;\">"), "{html}");
        assert_tiles(src, 0..0, &Broken);
        // So does an image that failed to load, away from the caret.
        let src = "A ![x](gone.png) b";
        let away = render(src, &parse(src), src.len()..src.len(), &Broken);
        assert!(
            away[0].html.contains("<span class=\"i imgsrc image-error\" title=\"gone.png was not found\">"),
            "{}",
            away[0].html
        );
        let near = render(src, &parse(src), 4..4, &Broken);
        assert!(!near[0].html.contains("image-error"), "{}", near[0].html);
    }

    #[test]
    fn code_blocks_are_highlighted() {
        let src = "```rust\nlet x = \"é\"; // hi\n```";
        let html: String = render(src, &parse(src), 0..0, &NoResources).into_iter().map(|b| b.html).collect();
        assert!(html.contains("<span class=\"src lang-rust\"><span class=\"tk-kw\" data-o=\"8\">let</span>"), "{html}");
        assert!(html.contains("<span class=\"tk-str\" data-o=\"16\">&quot;é&quot;</span>"), "{html}");
        assert!(html.contains("<span class=\"tk-com\" data-o=\"22\">// hi</span>"), "{html}");
        assert_tiles(src, 0..0, &NoResources);
        assert_tiles(src, 10..10, &NoResources);
    }

    #[test]
    fn code_in_a_quote_or_list_hides_their_insets() {
        // Each line's `> ` is syntax, as the paragraph's would be.
        let src = "> ```\n> one\n>\n> two\n> ```";
        let html: String = render(src, &parse(src), 0..0, &NoResources).into_iter().map(|b| b.html).collect();
        assert!(
            html.contains(
                "<span class=\"src\"><span data-o=\"8\">one\n</span><span class=\"mk\" data-o=\"12\">&gt;</span>\
                 <span data-o=\"13\">\n</span><span class=\"mk\" data-o=\"14\">&gt; </span><span data-o=\"16\">two</span>"
            ),
            "{html}"
        );
        // A list item's indentation too, highlighted as if spaces.
        let src = "- ```rust\n  let a;\n  let b;\n  ```";
        let html: String = render(src, &parse(src), 0..0, &NoResources).into_iter().map(|b| b.html).collect();
        assert!(
            html.contains("<span class=\"mk\" data-o=\"19\">  </span><span class=\"tk-kw\" data-o=\"21\">let</span>"),
            "{html}"
        );
        // Top-level code keeps its indentation.
        let src = "```\na\n  b\n```";
        let html: String = render(src, &parse(src), 0..0, &NoResources).into_iter().map(|b| b.html).collect();
        assert!(html.contains("<span data-o=\"4\">a\n  b</span>"), "{html}");
        for src in ["> ```\n> one\n>\n> two\n> ```", "- ```rust\n  let a;\n  let b;\n  ```"] {
            for at in [0, 9, 14, src.len()] {
                assert_tiles(src, at..at, &NoResources);
            }
        }
    }

    #[test]
    fn numbered_blocks_carry_their_numbers() {
        let src = "# H\n\n![Cap](f.png)\n\n| a |\n|---|\n| 1 |\n: T\n\n$$ x $$ {#e}\n\n::: lemma\nL.\n:::";
        let view = render(src, &parse(src), 0..0, &All);
        let html: String = view.iter().map(|b| b.html.as_str()).collect();
        assert!(html.contains("<div class=\"b h h1 on\" data-num=\"N0\">"), "{html}");
        assert!(html.contains("<div class=\"b figure\" data-cap=\"N5: Cap\">"));
        assert!(html.contains("<span class=\"caption\" data-num=\"N20\">"));
        assert!(html.contains("<div class=\"b mathblock\" data-num=\"N43\" spellcheck=\"false\">"));
        assert!(html.contains("<span class=\"chead untitled\" data-name=\"N57\">"));
    }

    #[test]
    fn links_to_no_heading_are_marked() {
        let src = "[a](#plan) [b](#gone) [c](https://x.org/#gone)";
        let html = &render(src, &parse(src), 0..0, &All)[0].html;
        assert!(html.contains("<span class=\"i link on\" data-href=\"#plan\">"), "{html}");
        assert!(
            html.contains("<span class=\"i link missing\" data-href=\"#gone\" title=\"No heading named #gone\">"),
            "{html}"
        );
        assert!(html.contains("<span class=\"i link\" data-href=\"https://x.org/#gone\">"), "{html}");
    }

    #[test]
    fn footnote_references_read_as_their_number() {
        let src = "A[^1] b[^none][^gone].\n\n[^1]: Foot\n";
        let away = render(src, &parse(src), src.len()..src.len(), &All);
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
                "<span class=\"i fnref missing\" title=\"No such footnote\"><span data-o=\"14\">[^gone]</span></span>"
            ),
            "{}",
            away[0].html
        );
        let near = render(src, &parse(src), 2..2, &All);
        assert!(near[0].html.contains("<span class=\"i fnref on\" data-ref=\"1\""), "{}", near[0].html);
    }

    #[test]
    fn references_show_what_they_point_to() {
        let src = "see @tbl-a and @nope.";
        let away = render(src, &parse(src), src.len()..src.len(), &All);
        assert!(away[0].html.contains(
            "<span class=\"i ref\" data-ref=\"Table &lt;tbl-a&gt;\"><span class=\"mk\" data-o=\"4\">@tbl-a</span></span>"
        ));
        assert!(
            away[0].html.contains(
                "<span class=\"i ref missing\" title=\"No such label\"><span data-o=\"15\">@nope</span></span>"
            )
        );
        let cite = render("see @nobib", &parse("see @nobib"), 0..0, &All);
        assert!(cite[0].html.contains("title=\"Not in the bibliography\""), "{}", cite[0].html);
        let near = render(src, &parse(src), 5..5, &All);
        assert!(near[0].html.contains("<span class=\"i ref on\" data-ref="));
        let unresolved = render(src, &parse(src), 0..0, &NoResources);
        assert!(unresolved[0].html.contains("<span class=\"ref\" data-o=\"4\">@tbl-a</span>"));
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
        let doc = parse(SAMPLE);
        let pieces = layout(SAMPLE, &doc);
        let mut positions: Vec<usize> = SAMPLE.char_indices().map(|(i, _)| i).step_by(3).collect();
        positions.push(SAMPLE.len());
        for piece in &pieces {
            let mut seen: std::collections::HashMap<Option<(usize, usize)>, String> = Default::default();
            for &p in &positions {
                let key = selection_key(piece, &(p..p));
                let html = render_piece(SAMPLE, &doc, piece, p..p, &All);
                if let Some(prev) = seen.get(&key) {
                    assert_eq!(prev, &html, "piece {:?} at {p}", piece.span);
                } else {
                    seen.insert(key, html);
                }
            }
        }
    }

    #[test]
    fn alerts_tile_and_are_callouts() {
        for src in [
            "<details>\n<summary>How *to*</summary>\n\nRun.\n</details>",
            "<details open><summary>S</summary>\nB\n</details>\n\nx",
            "<details>\nNo summary.\n</details>",
            "> [!NOTE]\n> Use *this*.\n>\n> Two.",
            "> [!TIP] Better {#tip-a}\n> a\nlazy",
            "> [!WARNING]",
            "x\n\n> [!caution]\n> - a\n",
            "<p align=\"center\">\n  <img src=\"a.png\">\n  <b>x</b>\n</p>\n\nz",
            "<p align=\"right\">*Signed*</p>",
            "<h1 align=\"center\">My *App*</h1>\n\nx",
            "<a name=\"top\"></a>\n\n## <a id=\"i\"></a>In\n\n[up](#top)",
            "<table>\n<tr><th>A</th><th>B</th></tr>\n<tr><td colspan=2>*x*</td></tr>\n</table>\n\nz",
            "<center>\n\n**c**\n\n</center>\n\n<center>x</center>",
            "<dl>\n  <dt>T *t*</dt>\n  <dd>d</dd>\n  <dd></dd>\n<dt></dt>\n</dl>",
            "<ul>\n  <li>one</li> more\n  <li>two</li>\n</ul>",
            "Title\n=====\n\nTwo *lines*\nof it {#sec}\n---\n\n- a\n  --",
            "| a | b |\n|---|---|\n| `x \\| y \\|` | z |",
            "Text\n\n    fn a() {\n\n\t  b\n    }\n\n- i\n\n      code",
            "[bar]: /b\n  \"Bar\"\n# H\n[x]: /x\n\n[bar] [x]",
            "<ol start=2>\n  <li>a *b*</li>\n  <li>\n    c\n  </li>\n</ol>\n\n<ul><li>x</li><li></li></ul>",
            "<ul>\n  <li>a\n    <ul>\n      <li>b</li>\n    </ul>\n  </li>\n</ul>",
            "<blockquote>\n\n> q\n\n- l\n\n</blockquote>\n\n<blockquote>one\ntwo</blockquote>",
            "<pre>\n  a &lt; b\n</pre>\n\n<pre><code>x</code></pre>",
            "<q>a **b**</q> <q>",
            "<abbr title=\"t\">A</abbr> <small>**b**</small> <span>",
            "Tom &amp; Jerry&nbsp;&copy; &bogus; <code>&lt;a&gt;</code> <code>",
            "<picture>\n  <source srcset=\"d.png\">\n  <img alt=\"L\" src=\"l.png\">\n</picture>\n\nx <picture><img src=\"a.png\"></picture> y",
            "<div align=\"center\">\n\n# T\n\n- a\n\n</div>",
        ] {
            let mut positions: Vec<usize> = src.char_indices().map(|(i, _)| i).collect();
            positions.push(src.len());
            for p in positions {
                assert_tiles(src, p..p, &All);
            }
        }
        let view = render("> [!TIP]\n> a", &parse("> [!TIP]\n> a"), 0..0, &NoResources);
        assert!(view[0].html.contains("callout tip"), "{}", view[0].html);
        let src = "<h2 align=\"right\">Hi</h2>";
        let view = render(src, &parse(src), 0..0, &NoResources);
        assert!(view[0].html.contains("class=\"b h h2 on\" style=\"text-align:right\""), "{}", view[0].html);
        let src = "<p align=\"center\">Hi</p>";
        let view = render(src, &parse(src), src.len()..src.len(), &NoResources);
        assert!(view[0].html.contains("class=\"b aligned on\" style=\"text-align:center\""), "{}", view[0].html);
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
            "```",
            "$$\n",
            "::: note",
            "|a|\n|-|",
            "a\n\n\n\nb\n\n",
        ] {
            assert_tiles(src, 0..0, &All);
            assert_tiles(src, src.len()..src.len(), &All);
        }
    }

    #[test]
    fn blank_lines_get_their_own_blocks() {
        let view = render("a\n\n\nb\n", &parse("a\n\n\nb\n"), 0..0, &NoResources);
        let spans: Vec<Span> = view.iter().map(|v| v.span.clone()).collect();
        assert_eq!(spans, vec![0..1, 2..2, 3..3, 4..5, 6..6]);
    }

    #[test]
    fn empty_document_has_one_line() {
        let view = render("", &parse(""), 0..0, &NoResources);
        assert_eq!(view.len(), 1);
        assert_eq!(view[0].span, 0..0);
    }

    #[test]
    fn markers_are_on_only_near_the_caret() {
        let src = "a **b** c";
        let away = render(src, &parse(src), 0..0, &NoResources);
        assert!(away[0].html.contains("<strong class=\"i\">"));
        let near = render(src, &parse(src), 3..3, &NoResources);
        assert!(near[0].html.contains("<strong class=\"i on\">"));
    }

    #[test]
    fn widgets_replace_inactive_math_and_images() {
        let src = "x $y$ ![a](p.png)\n\nz";
        let away = render(src, &parse(src), src.len()..src.len(), &All);
        assert!(away[0].html.contains("class=\"w math\""));
        assert!(away[0].html.contains("<img src=\"asset://p.png\""));
        let near = render(src, &parse(src), 3..3, &All);
        assert!(near[0].html.contains("mathsrc on"));
    }

    #[test]
    fn emoji_show_their_shortcode_by_the_caret() {
        let src = "Go :tada:";
        let away = &render(src, &parse(src), 0..0, &NoResources)[0].html;
        assert!(
            away.contains(
                "<span class=\"i emoji\" data-emoji=\"🎉\"><span class=\"mk\" data-o=\"3\">:tada:</span></span>"
            ),
            "{away}"
        );
        let near = &render(src, &parse(src), 9..9, &NoResources)[0].html;
        assert!(near.contains("class=\"i emoji on\""), "{near}");
    }

    #[test]
    fn toc_lines_list_the_headings_away_from_the_caret() {
        let src = "# Intro\n\n[TOC]\n\n## Scope & aims\n";
        let piece =
            |sel| render(src, &parse(src), sel, &NoResources).into_iter().find(|v| v.span.start == 9).unwrap().html;
        let toc = &piece(0..0);
        assert!(toc.contains("class=\"w toc\" contenteditable=\"false\" data-ws=\"0\" data-we=\"5\""), "{toc}");
        assert!(toc.contains("<span class=\"toc-title\">Contents</span>"), "{toc}");
        assert!(toc.contains("data-toc=\"0\" style=\"padding-left:0em\">Intro</span>"), "{toc}");
        assert!(toc.contains("data-toc=\"1\" style=\"padding-left:1.2em\">Scope &amp; aims</span>"), "{toc}");
        assert!(!toc.contains("[TOC]"));
        let near = piece(10..10);
        assert!(near.contains("[TOC]") && !near.contains("toc-item"), "{near}");
        let none = render("x\n\n[TOC]", &parse("x\n\n[TOC]"), 0..0, &NoResources);
        assert!(none.last().unwrap().html.contains("Headings appear here."));
    }

    #[test]
    fn offsets_are_relative_to_the_block() {
        let a = render("x\n\nsame", &parse("x\n\nsame"), 0..0, &NoResources);
        let b = render("xyz\n\nsame", &parse("xyz\n\nsame"), 0..0, &NoResources);
        assert_eq!(a.last().unwrap().html, b.last().unwrap().html);
    }

    #[test]
    fn escapes_html() {
        let src = "<b>&\"";
        let v = render(src, &parse(src), 0..0, &NoResources);
        assert!(v[0].html.contains("&lt;b&gt;&amp;&quot;"));
    }

    #[test]
    fn page_breaks_show_as_a_line() {
        let src = "a\n\n\\newpage\n";
        let away = render(src, &parse(src), 0..0, &NoResources);
        assert!(away[2].html.starts_with("<div class=\"b pagebreak\""), "{}", away[2].html);
        assert!(away[2].html.contains("<span class=\"rule\""), "{}", away[2].html);
    }
}
