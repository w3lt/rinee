//! Lays a Rin document out on pages.

use std::collections::HashMap;
use std::fmt::Write as _;

use rinc::ast::*;

use crate::font::Font;
use crate::pdf::{self, Info, Link, Page, num, shown};

/// A4, in points; `paper: letter` (or `us-letter`) in the front matter
/// picks US Letter.
const A4: (f32, f32) = (595.28, 841.89);
const US_LETTER: (f32, f32) = (612.0, 792.0);
/// The margins: 2.2 cm at the sides, 2.4 cm at the top and bottom.
const MARGIN_X: f32 = 62.36;
const MARGIN_Y: f32 = 68.03;
const BODY: f32 = 11.0;
const CODE: f32 = 9.0;
/// Line height, as a multiple of the font size.
const LEADING: f32 = 1.4;
/// The space between blocks.
const GAP: f32 = 7.0;
/// How far lists, quotes and definitions indent their content.
const INDENT: f32 = 18.0;
const LINK: [u8; 3] = [26, 86, 168];
const HIGHLIGHT: [u8; 3] = [255, 236, 128];

/// The PDF of `doc`.
pub fn document(doc: &Document) -> Vec<u8> {
    let fm = doc.front_matter.as_ref();
    let get = |key| fm.and_then(|f| f.get(key)).map(str::trim).filter(|v| !v.is_empty());
    let size = if matches!(get("paper"), Some("letter" | "us-letter")) { US_LETTER } else { A4 };
    let numbered = get("numbering") == Some("true");
    let mut l = Layout::new(size, Numbers::of(doc, numbered));

    if let Some(title) = get("title") {
        l.text_line(title, &Style::new(Font::Bold, 20.0), Align::Center);
    }
    for (key, size) in [("subtitle", 13.0), ("author", BODY), ("date", BODY)] {
        if let Some(v) = get(key) {
            l.text_line(v, &Style::new(Font::Regular, size), Align::Center);
        }
    }
    if get("title").is_some() {
        l.gap(3.0 * GAP);
    }
    l.blocks(&doc.blocks);
    l.notes();

    let info = Info { title: get("title").map(str::to_owned), author: get("author").map(str::to_owned) };
    pdf::write(&l.finish(), size, &info)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Align {
    Left,
    Center,
    Right,
}

impl From<rinc::ast::Align> for Align {
    fn from(a: rinc::ast::Align) -> Self {
        match a {
            rinc::ast::Align::Left => Self::Left,
            rinc::ast::Align::Center => Self::Center,
            rinc::ast::Align::Right => Self::Right,
        }
    }
}

/// How a run of text is set.
#[derive(Clone, Debug, PartialEq)]
struct Style {
    font: Font,
    size: f32,
    color: Option<[u8; 3]>,
    background: Option<[u8; 3]>,
    strike: bool,
    /// How far above the baseline it sits (below, if negative).
    rise: f32,
    link: Option<String>,
}

impl Style {
    fn new(font: Font, size: f32) -> Self {
        Self { font, size, color: None, background: None, strike: false, rise: 0.0, link: None }
    }

    /// Smaller and raised (`up`) or lowered: a superscript or subscript.
    fn shifted(&self, up: bool) -> Self {
        let rise = if up { self.size * 0.35 } else { -self.size * 0.15 };
        Self { size: self.size * 0.7, rise: self.rise + rise, ..self.clone() }
    }
}

/// Text that stays on one line: parts in their styles with no space between.
#[derive(Clone, Debug, PartialEq)]
struct Word {
    parts: Vec<(String, Style)>,
    width: f32,
    /// The width of the space before it; it goes away at a line's start.
    space: f32,
    /// Whether a line break comes before it.
    newline: bool,
}

/// Collects inline text into words.
#[derive(Default)]
struct Words {
    out: Vec<Word>,
    space: Option<f32>,
    newline: bool,
}

impl Words {
    fn text(&mut self, text: &str, style: &Style) {
        for (i, chunk) in text.split(' ').enumerate() {
            if i > 0 {
                self.space(style);
            }
            if !chunk.is_empty() {
                self.push(chunk, style);
            }
        }
    }

    fn space(&mut self, style: &Style) {
        self.space = Some(style.font.width(" ", style.size));
    }

    fn newline(&mut self) {
        self.newline = true;
        self.space = None;
    }

    fn push(&mut self, text: &str, style: &Style) {
        let width = style.font.width(text, style.size);
        match self.out.last_mut() {
            Some(last) if self.space.is_none() && !self.newline => {
                last.parts.push((text.to_owned(), style.clone()));
                last.width += width;
            }
            _ => self.out.push(Word {
                parts: vec![(text.to_owned(), style.clone())],
                width,
                space: self.space.unwrap_or(0.0),
                newline: self.newline,
            }),
        }
        self.space = None;
        self.newline = false;
    }
}

/// `words` split into lines no wider than `width`; a word wider than that
/// has a line of its own.
fn wrap(words: &[Word], width: f32) -> Vec<&[Word]> {
    let mut lines = Vec::new();
    let (mut start, mut used) = (0, 0.0);
    for (i, w) in words.iter().enumerate() {
        if i > start && (w.newline || used + w.space + w.width > width) {
            lines.push(&words[start..i]);
            start = i;
        }
        used = if i == start { w.width } else { used + w.space + w.width };
    }
    if start < words.len() {
        lines.push(&words[start..]);
    }
    lines
}

fn line_width(words: &[Word]) -> f32 {
    words.iter().enumerate().map(|(i, w)| if i == 0 { w.width } else { w.space + w.width }).sum()
}

/// What numbered blocks are labeled and what references read, worked out
/// before layout so that a reference can come before what it refers to.
#[derive(Default)]
struct Numbers<'a> {
    /// How each numbered block is labeled ("1.2", "Figure 3", "(2)",
    /// "Theorem 1"), by the offset its span starts at.
    blocks: HashMap<usize, String>,
    /// What `@label` reads as.
    targets: HashMap<String, String>,
    /// The footnotes' text, by id.
    notes: HashMap<&'a str, &'a [Block]>,
}

impl<'a> Numbers<'a> {
    /// Headings are numbered only when `numbered`.
    fn of(doc: &'a Document, numbered: bool) -> Self {
        let mut c = Counter { numbered, top: top_level(&doc.blocks), ..Counter::default() };
        c.blocks(&doc.blocks);
        c.out
    }
}

/// The level of the biggest heading: numbers count from it.
fn top_level(blocks: &[Block]) -> u8 {
    let levels = blocks.iter().filter_map(|b| match b.kind {
        BlockKind::Heading { level, .. } => Some(level),
        _ => None,
    });
    levels.min().unwrap_or(1)
}

#[derive(Default)]
struct Counter<'a> {
    numbered: bool,
    top: u8,
    headings: [usize; 6],
    counts: HashMap<&'static str, usize>,
    out: Numbers<'a>,
}

impl<'a> Counter<'a> {
    fn next(&mut self, what: &'static str) -> usize {
        let n = self.counts.entry(what).or_default();
        *n += 1;
        *n
    }

    fn label(&mut self, b: &Block, mark: String, target: String, label: Option<&String>) {
        if let Some(label) = label {
            self.out.targets.insert(label.clone(), target);
        }
        self.out.blocks.insert(b.span.start, mark);
    }

    fn blocks(&mut self, blocks: &'a [Block]) {
        for b in blocks {
            match &b.kind {
                BlockKind::Heading { level, content, label } => {
                    if !self.numbered {
                        if let Some(label) = label {
                            self.out.targets.insert(label.clone(), plain_text(content));
                        }
                        continue;
                    }
                    let depth = usize::from(level.saturating_sub(self.top)).min(5);
                    self.headings[depth] += 1;
                    self.headings[depth + 1..].fill(0);
                    let n: Vec<String> = self.headings[..=depth].iter().map(usize::to_string).collect();
                    let n = n.join(".");
                    self.label(b, n.clone(), format!("Section {n}"), label.as_ref());
                }
                BlockKind::Figure { label, .. } => {
                    let mark = format!("Figure {}", self.next("figure"));
                    self.label(b, mark.clone(), mark, label.as_ref());
                }
                BlockKind::Table(t) if t.caption.is_some() || t.label.is_some() => {
                    let mark = format!("Table {}", self.next("table"));
                    self.label(b, mark.clone(), mark, t.label.as_ref());
                }
                BlockKind::MathBlock { label: label @ Some(_), .. } => {
                    let n = self.next("equation");
                    self.label(b, format!("({n})"), format!("Equation ({n})"), label.as_ref());
                }
                BlockKind::Container { kind, label, blocks, .. } => {
                    let name = kind_name(*kind);
                    let mark = match kind {
                        ContainerKind::Theorem
                        | ContainerKind::Lemma
                        | ContainerKind::Definition
                        | ContainerKind::Example => format!("{name} {}", self.next(kind.name())),
                        _ => name.to_owned(),
                    };
                    self.label(b, mark.clone(), mark, label.as_ref());
                    self.blocks(blocks);
                }
                BlockKind::Quote(inner) => self.blocks(inner),
                BlockKind::List(list) => list.items.iter().for_each(|it| self.blocks(&it.blocks)),
                BlockKind::DefList(items) => {
                    for item in items {
                        item.defs.iter().for_each(|d| self.blocks(&d.blocks));
                    }
                }
                BlockKind::FootnoteDef { id, blocks } => {
                    self.out.notes.entry(id).or_insert(blocks);
                    self.blocks(blocks);
                }
                _ => {}
            }
        }
    }
}

/// A container kind's name as a reader sees it.
fn kind_name(kind: ContainerKind) -> &'static str {
    match kind {
        ContainerKind::Note => "Note",
        ContainerKind::Tip => "Tip",
        ContainerKind::Warning => "Warning",
        ContainerKind::Important => "Important",
        ContainerKind::Caution => "Caution",
        ContainerKind::Details => "Details",
        ContainerKind::Theorem => "Theorem",
        ContainerKind::Lemma => "Lemma",
        ContainerKind::Definition => "Definition",
        ContainerKind::Proof => "Proof",
        ContainerKind::Example => "Example",
    }
}

/// A gray rectangle drawn beside or behind every line while a block is
/// open: a quote's bar, a code block's background.
#[derive(Clone, Copy, Debug)]
struct Deco {
    x: f32,
    width: f32,
    gray: f32,
}

struct Layout<'a> {
    size: (f32, f32),
    numbers: Numbers<'a>,
    pages: Vec<Page>,
    page: Page,
    /// The top of the next line, in points from the page's bottom.
    y: f32,
    /// The column text is set in.
    left: f32,
    right: f32,
    decos: Vec<Deco>,
    /// A list item's marker, drawn beside the next line: its text and the
    /// right edge to set it against.
    marker: Option<(Vec<Word>, f32)>,
    /// Whether paragraphs are in a tight list's item: no space after them.
    tight: bool,
    /// The footnotes in the order the text first refers to them.
    note_order: Vec<String>,
}

impl<'a> Layout<'a> {
    fn new(size: (f32, f32), numbers: Numbers<'a>) -> Self {
        Self {
            size,
            numbers,
            pages: Vec::new(),
            page: Page::default(),
            y: size.1 - MARGIN_Y,
            left: MARGIN_X,
            right: size.0 - MARGIN_X,
            decos: Vec::new(),
            marker: None,
            tight: false,
            note_order: Vec::new(),
        }
    }

    fn top(&self) -> f32 {
        self.size.1 - MARGIN_Y
    }

    fn new_page(&mut self) {
        let n = self.pages.len() + 1;
        let number = word(&n.to_string(), Style::new(Font::Regular, 9.0));
        let width = number.width;
        self.draw_words(&[number], (self.size.0 - width) / 2.0, MARGIN_Y / 2.0);
        self.pages.push(std::mem::take(&mut self.page));
        self.y = self.top();
    }

    fn finish(mut self) -> Vec<Page> {
        self.new_page();
        self.pages
    }

    /// Takes `h` points of the page for a line or a box, starting a page
    /// if they don't fit; returns the top of the space taken.
    fn advance(&mut self, h: f32) -> f32 {
        if self.y - h < MARGIN_Y && self.y < self.top() {
            self.new_page();
        }
        let top = self.y;
        self.y -= h;
        for d in self.decos.clone() {
            self.rect(d.x, self.y, d.width, h, [d.gray; 3].map(|g| (g * 255.0) as u8));
        }
        top
    }

    /// Space between blocks; none at a page's top.
    fn gap(&mut self, h: f32) {
        if self.y >= self.top() {
            return;
        }
        if self.y - h < MARGIN_Y {
            self.new_page();
        } else {
            self.advance(h);
        }
    }

    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: [u8; 3]) {
        let _ = writeln!(self.page.content, "{} rg {} {} {} {} re f", rgb(color), num(x), num(y), num(w), num(h));
    }

    fn rule(&mut self, x0: f32, x1: f32, y: f32, width: f32) {
        let _ = writeln!(self.page.content, "0 G {} w {} {} m {} {} l S", num(width), num(x0), num(y), num(x1), num(y));
    }

    fn blocks(&mut self, blocks: &'a [Block]) {
        for b in blocks {
            self.block(b);
        }
    }

    fn block(&mut self, b: &'a Block) {
        let mark = self.numbers.blocks.get(&b.span.start).cloned();
        match &b.kind {
            BlockKind::Paragraph(content) => {
                self.paragraph(content, &Style::new(Font::Regular, BODY), Align::Left);
                self.gap(if self.tight { 0.0 } else { GAP });
            }
            BlockKind::Heading { level, content, .. } => {
                let size = [18.0, 15.0, 13.0, 12.0, BODY, BODY][usize::from((*level).clamp(1, 6) - 1)];
                self.gap(size * 0.8);
                // A heading stays with the lines after it.
                if self.y - size * LEADING - 3.0 * BODY * LEADING < MARGIN_Y {
                    self.new_page();
                }
                let style = Style::new(Font::Bold, size);
                let mut words = Words::default();
                if let Some(n) = mark {
                    words.text(&format!("{n} "), &style);
                }
                self.inlines(content, &style, &mut words);
                self.lines(&words.out, size, Align::Left);
                self.gap(size * 0.4);
            }
            BlockKind::Figure { image, .. } => {
                let (url, alt) = match &image.kind {
                    InlineKind::Image { url, alt, .. } => (url.as_str(), alt.as_str()),
                    _ => ("", ""),
                };
                // Images are not drawn yet: the figure shows where it is.
                self.text_line(&format!("[{url}]"), &Style::new(Font::Mono, CODE), Align::Center);
                let mark = mark.unwrap_or_default();
                let caption = if alt.is_empty() { mark } else { format!("{mark}: {alt}") };
                self.text_line(&caption, &Style::new(Font::Regular, BODY), Align::Center);
                self.gap(GAP);
            }
            BlockKind::CodeBlock { code, .. } => self.code(code),
            BlockKind::MathBlock { math, .. } => {
                // Formulas are set as written until rinpdf typesets Rin math.
                let mut words = Words::default();
                words.text(&math.split_whitespace().collect::<Vec<_>>().join(" "), &Style::new(Font::Mono, BODY));
                let baseline = self.lines(&words.out, BODY, Align::Center);
                if let Some(n) = mark {
                    let number = word(&n, Style::new(Font::Regular, BODY));
                    let x = self.right - number.width;
                    self.draw_words(&[number], x, baseline);
                }
                self.gap(GAP);
            }
            BlockKind::Quote(inner) => {
                self.indented(Some(Deco { x: self.left, width: 2.0, gray: 0.75 }), 12.0, inner);
                self.gap(GAP);
            }
            BlockKind::List(list) => {
                for (i, item) in list.items.iter().enumerate() {
                    let marker = match (item.task, list.ordered) {
                        (Some(true), _) => "[x]".to_owned(),
                        (Some(false), _) => "[ ]".to_owned(),
                        (None, true) => format!("{}.", list.start + i as u64),
                        (None, false) => "•".to_owned(),
                    };
                    self.item(&marker, &item.blocks, list.tight);
                }
                self.gap(GAP);
            }
            BlockKind::DefList(items) => {
                for item in items {
                    if let BlockKind::Paragraph(term) = &item.term.kind {
                        self.paragraph(term, &Style::new(Font::Bold, BODY), Align::Left);
                    }
                    for def in &item.defs {
                        self.indented(None, INDENT, &def.blocks);
                    }
                }
            }
            BlockKind::Table(table) => self.table(table, mark),
            BlockKind::Container { kind, title, blocks, .. } => {
                let style = Style::new(Font::Bold, BODY);
                let mut words = Words::default();
                words.text(&mark.unwrap_or_else(|| kind_name(*kind).to_owned()), &style);
                if !title.is_empty() {
                    words.text(" — ", &style);
                    self.inlines(title, &style, &mut words);
                }
                self.gap(GAP);
                let left = self.left;
                self.decos.push(Deco { x: left, width: 2.0, gray: 0.6 });
                self.left += 12.0;
                self.lines(&words.out, BODY, Align::Left);
                self.blocks(blocks);
                self.left = left;
                self.decos.pop();
                self.gap(GAP);
            }
            // Footnotes are set after the text (see `notes`).
            BlockKind::FootnoteDef { .. } => {}
            BlockKind::ThematicBreak => {
                self.gap(GAP);
                let top = self.advance(GAP);
                self.rule(self.left, self.right, top - GAP / 2.0, 0.5);
                self.gap(GAP);
            }
            BlockKind::PageBreak => {
                if self.y < self.top() {
                    self.new_page();
                }
            }
        }
    }

    /// `blocks` moved `by` points right, with `deco` along their left.
    fn indented(&mut self, deco: Option<Deco>, by: f32, blocks: &'a [Block]) {
        let left = self.left;
        self.decos.extend(deco);
        self.left += by;
        self.blocks(blocks);
        self.left = left;
        if deco.is_some() {
            self.decos.pop();
        }
    }

    fn item(&mut self, marker: &str, blocks: &'a [Block], tight: bool) {
        let mut words = Words::default();
        words.text(marker, &Style::new(Font::Regular, BODY));
        self.marker = Some((words.out, self.left + INDENT - 5.0));
        let outer = std::mem::replace(&mut self.tight, tight);
        self.indented(None, INDENT, blocks);
        self.tight = outer;
        if self.marker.is_some() {
            // An empty item.
            self.lines(&[], BODY, Align::Left);
        }
    }

    fn notes(&mut self) {
        if self.note_order.is_empty() {
            return;
        }
        self.gap(2.0 * GAP);
        let top = self.advance(GAP);
        self.rule(self.left, self.left + 120.0, top - GAP / 2.0, 0.5);
        // A footnote may refer to a footnote, which joins the list.
        let mut i = 0;
        while let Some(id) = self.note_order.get(i).cloned() {
            i += 1;
            let Some(blocks) = self.numbers.notes.get(id.as_str()).copied() else { continue };
            let mut words = Words::default();
            words.text(&format!("{i}."), &Style::new(Font::Regular, BODY));
            self.marker = Some((words.out, self.left + INDENT - 5.0));
            self.indented(None, INDENT, blocks);
        }
    }

    fn code(&mut self, code: &str) {
        let style = Style::new(Font::Mono, CODE);
        let pad = 6.0;
        let columns = (((self.right - self.left - 2.0 * pad) / Font::Mono.width(" ", CODE)) as usize).max(1);
        self.gap(GAP / 2.0);
        self.decos.push(Deco { x: self.left, width: self.right - self.left, gray: 0.95 });
        self.advance(pad / 2.0);
        for line in code.lines() {
            let chars: Vec<char> = line.replace('\t', "    ").chars().collect();
            for chunk in chars.chunks(columns).chain(chars.is_empty().then_some(&[][..])) {
                let text: String = chunk.iter().collect();
                let w = word(&text, style.clone());
                let top = self.advance(CODE * LEADING);
                self.draw_marker(top - CODE * LEADING + CODE * 0.3);
                self.draw_words(&[w], self.left + pad, top - CODE * LEADING + CODE * 0.3);
            }
        }
        self.advance(pad / 2.0);
        self.decos.pop();
        self.gap(GAP);
    }

    fn table(&mut self, table: &'a Table, mark: Option<String>) {
        let columns = table.aligns.len().max(1);
        let pad = 4.0;
        let width = (self.right - self.left) / columns as f32;
        self.gap(GAP);
        let top = self.advance(pad);
        self.rule(self.left, self.right, top, 0.8);
        for (r, row) in std::iter::once(&table.header).chain(&table.rows).enumerate() {
            let style = Style::new(if r == 0 { Font::Bold } else { Font::Regular }, BODY);
            let cells: Vec<Vec<Word>> = row
                .iter()
                .map(|cell| {
                    let mut words = Words::default();
                    if cell.merge == Merge::None {
                        self.inlines(&cell.content, &style, &mut words);
                    }
                    words.out
                })
                .collect();
            let lines: Vec<Vec<&[Word]>> = cells.iter().map(|c| wrap(c, width - 2.0 * pad)).collect();
            let count = lines.iter().map(Vec::len).max().unwrap_or(0).max(1);
            let line_h = BODY * LEADING;
            let top = self.advance(count as f32 * line_h + pad);
            for (c, cell) in lines.iter().enumerate() {
                let align = table.aligns.get(c).copied().map_or(Align::Left, Align::from);
                let (x0, x1) = (self.left + c as f32 * width + pad, self.left + (c + 1) as f32 * width - pad);
                for (i, line) in cell.iter().enumerate() {
                    let baseline = top - (i + 1) as f32 * line_h + BODY * 0.3;
                    let lw = line_width(line);
                    let x = match align {
                        Align::Left => x0,
                        Align::Center => (x0 + x1 - lw) / 2.0,
                        Align::Right => x1 - lw,
                    };
                    self.draw_words(line, x, baseline);
                }
            }
            if r == 0 {
                self.rule(self.left, self.right, self.y + pad / 2.0, 0.5);
            }
        }
        self.rule(self.left, self.right, self.y, 0.8);
        if let Some(m) = &mark {
            let style = Style::new(Font::Regular, BODY);
            let mut words = Words::default();
            words.text(m, &style);
            if let Some(caption) = &table.caption {
                words.text(": ", &style);
                self.inlines(caption, &style, &mut words);
            }
            self.gap(GAP / 2.0);
            self.lines(&words.out, BODY, Align::Center);
        }
        self.gap(GAP);
    }

    fn paragraph(&mut self, content: &[Inline], style: &Style, align: Align) {
        let mut words = Words::default();
        self.inlines(content, style, &mut words);
        self.lines(&words.out, style.size, align);
    }

    /// Plain `text`, not Rin, on lines of its own.
    fn text_line(&mut self, text: &str, style: &Style, align: Align) {
        let mut words = Words::default();
        words.text(text, style);
        self.lines(&words.out, style.size, align);
    }

    /// Sets `words` on lines in the column; `size` is the text's size, which
    /// a bigger run on a line makes taller. Returns the last line's baseline.
    fn lines(&mut self, words: &[Word], size: f32, align: Align) -> f32 {
        let lines = wrap(words, self.right - self.left);
        let empty: &[Word] = &[];
        let mut baseline = self.y;
        for line in if lines.is_empty() { vec![empty] } else { lines } {
            let biggest = line.iter().flat_map(|w| &w.parts).map(|(_, s)| s.size).fold(size, f32::max);
            let h = biggest * LEADING;
            let top = self.advance(h);
            baseline = top - h + biggest * 0.3;
            self.draw_marker(baseline);
            let w = line_width(line);
            let x = match align {
                Align::Left => self.left,
                Align::Center => (self.left + self.right - w) / 2.0,
                Align::Right => self.right - w,
            };
            self.draw_words(line, x, baseline);
        }
        baseline
    }

    fn draw_marker(&mut self, baseline: f32) {
        if let Some((words, right)) = self.marker.take() {
            self.draw_words(&words, right - line_width(&words), baseline);
        }
    }

    fn draw_words(&mut self, words: &[Word], mut x: f32, baseline: f32) {
        for (i, w) in words.iter().enumerate() {
            if i > 0 {
                x += w.space;
            }
            for (text, style) in &w.parts {
                x += self.draw_text(text, style, x, baseline);
            }
        }
    }

    /// Draws `text` with its baseline at `y`; returns its width.
    fn draw_text(&mut self, text: &str, style: &Style, x: f32, y: f32) -> f32 {
        let size = style.size;
        let width = style.font.width(text, size);
        let y = y + style.rise;
        if let Some(bg) = style.background {
            self.rect(x, y - size * 0.25, width, size * 1.15, bg);
        }
        let _ = writeln!(
            self.page.content,
            "{} rg BT /{} {} Tf 1 0 0 1 {} {} Tm {} Tj ET",
            rgb(style.color.unwrap_or_default()),
            style.font.resource(),
            num(size),
            num(x),
            num(y),
            shown(text)
        );
        if style.strike {
            let color = rgb(style.color.unwrap_or_default());
            let y = num(y + size * 0.3);
            let _ = writeln!(self.page.content, "{} RG 0.6 w {} {y} m {} {y} l S", color, num(x), num(x + width));
        }
        if let Some(url) = &style.link {
            let rect = [x, y - size * 0.25, x + width, y + size * 0.9];
            self.page.links.push(Link { rect, url: url.clone() });
        }
        width
    }

    fn inlines(&mut self, inlines: &[Inline], style: &Style, out: &mut Words) {
        for i in inlines {
            match &i.kind {
                InlineKind::Text(t) => out.text(t, style),
                InlineKind::Escape(c) => out.text(c.encode_utf8(&mut [0; 4]), style),
                InlineKind::SoftBreak => out.space(style),
                InlineKind::HardBreak => out.newline(),
                // Inline formulas are set as written until rinpdf typesets
                // Rin math.
                InlineKind::Code { code: text, .. } | InlineKind::Math { math: text, .. } => {
                    out.text(text, &Style { font: Font::Mono, size: style.size * 0.92, ..style.clone() })
                }
                InlineKind::Emph(c) => {
                    let font = Font::styled(style.font.is_bold(), !style.font.is_italic());
                    self.inlines(c, &Style { font, ..style.clone() }, out);
                }
                InlineKind::Strong(c) => {
                    let font = Font::styled(true, style.font.is_italic());
                    self.inlines(c, &Style { font, ..style.clone() }, out);
                }
                InlineKind::Strike(c) => self.inlines(c, &Style { strike: true, ..style.clone() }, out),
                InlineKind::Highlight(c) => {
                    self.inlines(c, &Style { background: Some(HIGHLIGHT), ..style.clone() }, out)
                }
                InlineKind::Sub(c) => self.inlines(c, &style.shifted(false), out),
                InlineKind::Sup(c) => self.inlines(c, &style.shifted(true), out),
                InlineKind::Color { color, background, children } => {
                    let c = Some([color.r, color.g, color.b]);
                    let style = if *background {
                        Style { background: c, ..style.clone() }
                    } else {
                        Style { color: c, ..style.clone() }
                    };
                    self.inlines(children, &style, out);
                }
                InlineKind::Link { url, children, .. } => {
                    let style = Style { color: Some(LINK), link: Some(url.clone()), ..style.clone() };
                    self.inlines(children, &style, out);
                }
                // Images in text are not drawn yet: their alt text stands in.
                InlineKind::Image { alt, .. } => {
                    out.text(alt, &Style { font: Font::styled(style.font.is_bold(), true), ..style.clone() })
                }
                InlineKind::Ref(label) => {
                    let text = self.numbers.targets.get(label).cloned().unwrap_or_else(|| format!("@{label}"));
                    out.text(&text, style);
                }
                InlineKind::FootnoteRef(id) => {
                    let n = match self.note_order.iter().position(|n| n == id) {
                        Some(i) => i + 1,
                        None => {
                            self.note_order.push(id.clone());
                            self.note_order.len()
                        }
                    };
                    out.push(&n.to_string(), &style.shifted(true));
                }
            }
        }
    }
}

/// `text` in `style` as one word.
fn word(text: &str, style: Style) -> Word {
    Word {
        width: style.font.width(text, style.size),
        parts: vec![(text.to_owned(), style)],
        space: 0.0,
        newline: false,
    }
}

/// A color as PDF color components.
fn rgb(c: [u8; 3]) -> String {
    c.map(|v| num(f32::from(v) / 255.0)).join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<Word> {
        let mut w = Words::default();
        w.text(text, &Style::new(Font::Mono, 10.0));
        w.out
    }

    fn texts(lines: &[&[Word]]) -> Vec<String> {
        let line = |l: &[Word]| l.iter().map(|w| w.parts[0].0.clone()).collect::<Vec<_>>().join(" ");
        lines.iter().map(|l| line(l)).collect()
    }

    #[test]
    fn wraps_words_to_the_width() {
        // Courier at 10 points: 6 points a character.
        let w = words("aaa bbb ccc dddddddddd");
        assert_eq!(texts(&wrap(&w, 45.0)), ["aaa bbb", "ccc", "dddddddddd"]);
        assert_eq!(texts(&wrap(&w, 1000.0)), ["aaa bbb ccc dddddddddd"]);
    }

    #[test]
    fn a_word_is_its_parts_without_spaces() {
        let mut w = Words::default();
        w.text("plain", &Style::new(Font::Regular, 10.0));
        w.text("bold and", &Style::new(Font::Bold, 10.0));
        w.newline();
        w.text("next", &Style::new(Font::Regular, 10.0));
        let parts: Vec<usize> = w.out.iter().map(|w| w.parts.len()).collect();
        assert_eq!(parts, [2, 1, 1]);
        assert!(w.out[2].newline);
        assert_eq!(wrap(&w.out, 1000.0).len(), 2);
    }

    fn numbers(src: &str) -> (HashMap<String, String>, Vec<String>) {
        let doc = rinc::parse(src);
        let numbered = doc.front_matter.as_ref().and_then(|f| f.get("numbering")) == Some("true");
        let n = Numbers::of(&doc, numbered);
        let mut blocks: Vec<_> = n.blocks.into_iter().collect();
        blocks.sort();
        (n.targets, blocks.into_iter().map(|(_, m)| m).collect())
    }

    #[test]
    fn numbers_what_references_point_to() {
        let src = "---\nnumbering: true\n---\n# A\n\n## B {#b}\n\n![Cat](cat.png){#fig-cat}\n\n\
                   $$\nx\n$$ {#eq}\n\n::: theorem Big {#thm}\nIt holds.\n:::\n\n# C\n";
        let (targets, blocks) = numbers(src);
        assert_eq!(blocks, ["1", "1.1", "Figure 1", "(1)", "Theorem 1", "2"]);
        assert_eq!(targets["b"], "Section 1.1");
        assert_eq!(targets["fig-cat"], "Figure 1");
        assert_eq!(targets["eq"], "Equation (1)");
        assert_eq!(targets["thm"], "Theorem 1");
    }

    #[test]
    fn headings_are_numbered_only_when_asked() {
        let (targets, blocks) = numbers("# Intro {#intro}\n");
        assert!(blocks.is_empty());
        assert_eq!(targets["intro"], "Intro");
    }
}
