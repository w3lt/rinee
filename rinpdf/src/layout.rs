//! Lays a document out on pages.

mod table;

use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;
use std::sync::Arc;

use crate::doc::{Align, Block, Document, Formula, Inline, Length, Math, Paper};
use crate::font::{Font, FontError, Fonts, Shaped, Used};
use crate::math::{self, Item, Laid};
use crate::pdf::{self, FontFile, ImageFile, Info, Link, Mark, Page, Target, hex, num};

/// A4 and US Letter, in points.
const A4: (f32, f32) = (595.28, 841.89);
const US_LETTER: (f32, f32) = (612.0, 792.0);
/// The margins: 2.2 cm at the sides, 2.4 cm at the top and bottom.
pub(crate) const MARGIN_X: f32 = 62.36;
const MARGIN_Y: f32 = 68.03;
const BODY: f32 = 11.0;
const CODE: f32 = 9.0;
/// Line height, as a multiple of the font size.
const LEADING: f32 = 1.4;
/// The space between blocks.
const GAP: f32 = 7.0;
/// How far lists, quotes and definitions indent their content.
const INDENT: f32 = 18.0;
/// How far a callout's text is from its edges.
const CALLOUT_PAD: f32 = 12.0;
const LINK: [u8; 3] = [26, 86, 168];
const HIGHLIGHT: [u8; 3] = [255, 236, 128];

/// A page of `paper`, in points.
pub(crate) fn page_size(paper: Paper) -> (f32, f32) {
    match paper {
        Paper::A4 => A4,
        Paper::Letter => US_LETTER,
    }
}

/// The size of body text: `font_size`, if it is one, or 11 points.
pub(crate) fn body_size(font_size: Option<f32>) -> f32 {
    font_size.filter(|s| s.is_finite() && *s > 0.0).unwrap_or(BODY)
}

/// How high a figure may be on a page `page` points large, with body text
/// `body` points high: as high as the page's text, less two lines for its
/// caption.
pub(crate) fn room(page: (f32, f32), body: f32) -> f32 {
    page.1 - 2.0 * MARGIN_Y - 2.0 * body * LEADING
}

/// The PDF of `doc`.
pub fn document(doc: &Document) -> Result<crate::Pdf, FontError> {
    let size = page_size(doc.paper);
    let mut l = Layout::new(size);
    if let Some(family) = &doc.font {
        l.fonts = Fonts::with_text(family)?;
    }
    let body = body_size(doc.font_size);
    (l.body, l.mono) = (body, body * CODE / BODY);
    let scale = body / BODY;
    if let Some(title) = &doc.title {
        l.text_line(title, &Style::new(Font::Bold, 20.0 * scale), Align::Center);
    }
    for (line, size) in [(&doc.subtitle, 13.0 * scale), (&doc.author, body), (&doc.date, body)] {
        if let Some(v) = line {
            l.text_line(v, &Style::new(Font::Regular, size), Align::Center);
        }
    }
    if let Some((heading, text)) = &doc.abstract_ {
        l.gap(1.2 * body);
        l.text_line(heading, &Style::new(Font::Bold, body), Align::Center);
        // Justified, smaller, in a narrower column.
        let inset = (l.right - l.left) * 0.075;
        (l.left, l.right) = (l.left + inset, l.right - inset);
        let mut words = Words::new(&l.fonts);
        inlines(text, &Style::new(Font::Regular, body * 0.92), &mut words);
        l.set(&words.out, body * 0.92, Align::Left, true);
        (l.left, l.right) = (l.left - inset, l.right + inset);
    }
    if doc.title.is_some() || doc.abstract_.is_some() {
        l.gap(3.0 * GAP);
    }
    if let Some(heading) = &doc.toc {
        let mut entries = Vec::new();
        headings(&doc.blocks, &mut entries);
        l.contents(heading, &entries);
    }
    l.notes = doc.notes.clone();
    l.blocks(&doc.blocks);
    l.leftover_notes();
    l.number_contents();
    let info = Info { title: doc.title.clone(), author: doc.author.clone(), lang: doc.lang.clone() };
    let marks = std::mem::take(&mut l.marks);
    let images = std::mem::take(&mut l.images);
    let problems = std::mem::take(&mut l.problems);
    let (pages, fonts, missing) = l.finish()?;
    Ok(crate::Pdf { bytes: pdf::write(&pages, &fonts, &images, &marks, size, &info), missing, problems })
}

/// A layout's pages, the fonts to embed, and the characters no font has.
type Finished = (Vec<Page>, Vec<FontFile>, Vec<char>);

/// The headings in `blocks`, wherever they are, in order: as many as
/// the layout makes outline marks of.
fn headings<'a>(blocks: &'a [Block], out: &mut Vec<(u8, &'a [Inline])>) {
    for b in blocks {
        match b {
            Block::Heading { level, content } => out.push((*level, content)),
            Block::Quote(inner) | Block::Callout { blocks: inner, .. } => headings(inner, out),
            Block::List { items, .. } => items.iter().for_each(|(_, inner)| headings(inner, out)),
            Block::Definitions(items) => items.iter().flat_map(|(_, defs)| defs).for_each(|d| headings(d, out)),
            _ => {}
        }
    }
}

/// An entry of the table of contents, its page number to come: where its
/// last line is and where its text ends.
struct Entry {
    page: usize,
    baseline: f32,
    end: f32,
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
    /// Where clicking it goes.
    link: Option<Dest>,
}

/// Where a link goes: a web address, an anchor, or a footnote; or a heading,
/// by its place among the marks.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Dest {
    Url(String),
    Anchor(String),
    Note(usize),
    Heading(usize),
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

/// Text in one style, and the glyphs that set it: shaped, or a formula's.
#[derive(Clone, Debug, PartialEq)]
struct Run {
    text: String,
    shown: Shown,
    style: Style,
}

#[derive(Clone, Debug, PartialEq)]
enum Shown {
    Glyphs(Shaped),
    Formula(Arc<Laid>),
}

impl Run {
    /// `text` in `style`, in a run for each font that sets it: the style's,
    /// and its fallback for what it lacks.
    fn split(fonts: &Fonts, text: &str, style: &Style) -> Vec<Self> {
        fonts
            .segments(style.font, text)
            .into_iter()
            .map(|(text, font)| Self {
                text: text.to_owned(),
                shown: Shown::Glyphs(fonts.shape(font, text)),
                style: Style { font, ..style.clone() },
            })
            .collect()
    }

    fn width(&self) -> f32 {
        match &self.shown {
            Shown::Glyphs(glyphs) => glyphs.width(self.style.size),
            Shown::Formula(laid) => laid.width,
        }
    }
}

/// Text that stays on one line: runs in their styles with no space between.
#[derive(Clone, Debug, PartialEq)]
struct Word {
    parts: Vec<Run>,
    width: f32,
    /// The width of the space before it; it goes away at a line's start.
    space: f32,
    /// Whether a line break comes before it.
    newline: bool,
}

/// Collects inline text into words: what lies between the places a line
/// may break, by Unicode's rules (UAX #14).
struct Words {
    /// The faces text is set in.
    fonts: Fonts,
    out: Vec<Word>,
    /// The space before the next word, if a line may break before it: none
    /// wide between ideographs or after a hyphen.
    space: Option<f32>,
    newline: bool,
}

impl Words {
    fn new(fonts: &Fonts) -> Self {
        Self { fonts: fonts.clone(), out: Vec::new(), space: None, newline: false }
    }

    fn text(&mut self, text: &str, style: &Style) {
        let mut start = 0;
        for (end, chance) in unicode_linebreak::linebreaks(text) {
            let segment = &text[start..end];
            let word = segment.trim_end_matches(is_breaking_space);
            if !word.is_empty() {
                self.push(word, style);
            }
            if word.len() < segment.len() {
                self.space(style);
            } else if end < text.len() {
                self.space.get_or_insert(0.0);
            }
            if end < text.len() && chance == unicode_linebreak::BreakOpportunity::Mandatory {
                self.newline();
            }
            start = end;
        }
    }

    fn space(&mut self, style: &Style) {
        self.space = Some(self.fonts.width(style.font, " ", style.size));
    }

    fn newline(&mut self) {
        self.newline = true;
        self.space = None;
    }

    /// A line break of the document's own: one with no text on its line
    /// before it leaves a blank line.
    fn line_break(&mut self) {
        if self.newline || self.out.is_empty() {
            self.out.push(Word { parts: Vec::new(), width: 0.0, space: 0.0, newline: self.newline });
        }
        self.newline();
    }

    fn push(&mut self, text: &str, style: &Style) {
        let runs = Run::split(&self.fonts, text, style);
        self.push_runs(runs);
    }

    /// `math` typeset in a line of text.
    fn formula(&mut self, math: &Math, style: &Style) {
        let laid = math::lay_out(&self.fonts, math, style.size, false);
        self.push_runs(vec![Run { text: math.text(), shown: Shown::Formula(Arc::new(laid)), style: style.clone() }]);
    }

    /// `runs` after what comes before, or as a word of their own after a
    /// space or a line break.
    fn push_runs(&mut self, runs: Vec<Run>) {
        let width = runs.iter().map(Run::width).sum();
        match self.out.last_mut() {
            Some(last) if self.space.is_none() && !self.newline => {
                last.parts.extend(runs);
                last.width += width;
            }
            _ => self.out.push(Word { parts: runs, width, space: self.space.unwrap_or(0.0), newline: self.newline }),
        }
        self.space = None;
        self.newline = false;
    }
}

/// The size of a heading of `level` over text of the size `body`.
fn heading_size(level: u8, body: f32) -> f32 {
    [18.0, 15.0, 13.0, 12.0, BODY, BODY][usize::from(level.clamp(1, 6) - 1)] * body / BODY
}

/// Whether `c` is white space a line may break at, unlike a no-break space.
fn is_breaking_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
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

/// How much wider each gap on `line` gets to fill `width`, and whether
/// every gap stretches: only spaces do, unless the line has none, as in
/// Chinese or Japanese.
fn spread(line: &[Word], width: f32) -> (f32, bool) {
    let extra = width - line_width(line);
    let gaps = line.len().saturating_sub(1);
    let spaces = line.iter().skip(1).filter(|w| w.space > 0.0).count();
    if extra <= 0.0 || gaps == 0 {
        (0.0, false)
    } else if spaces > 0 {
        (extra / spaces as f32, false)
    } else {
        (extra / gaps as f32, true)
    }
}

fn line_width(words: &[Word]) -> f32 {
    words.iter().enumerate().map(|(i, w)| if i == 0 { w.width } else { w.space + w.width }).sum()
}

/// A rectangle drawn beside or behind every line while a block is open: a
/// quote's bar, a code block's background.
#[derive(Clone, Copy, Debug)]
struct Deco {
    x: f32,
    width: f32,
    color: [u8; 3],
}

/// A line of a footnote, set apart to go at a page's foot: drawn with its
/// top at `top`, to be moved where it goes.
struct NoteLine {
    top: f32,
    height: f32,
    /// Whether the next is on its page.
    tied: bool,
    content: String,
    links: Vec<Link>,
    internal: Vec<([f32; 4], Dest)>,
    places: Vec<(Dest, f32)>,
}

/// The size of footnotes' text.
const NOTE: f32 = 9.0;
/// The space above a page's footnotes, where their rule is.
const FOOT_GAP: f32 = 2.0 * GAP;
/// What rounding may add to a height or a width.
const SLACK: f32 = 0.01;

/// Whether `height` fits in `room`, but for rounding.
fn fits(height: f32, room: f32) -> bool {
    height <= room + SLACK
}

/// How many of `lines` go in `room`, the first ones, no two tied apart.
fn fitting<'a>(lines: impl IntoIterator<Item = &'a NoteLine>, room: f32) -> usize {
    let (mut height, mut count) = (0.0, 0);
    for (i, line) in lines.into_iter().enumerate() {
        height += line.height;
        if !fits(height, room) {
            break;
        }
        if !line.tied {
            count = i + 1;
        }
    }
    count
}

/// How many of `lines` can't be apart from the first.
fn first_tied<'a>(lines: impl IntoIterator<Item = &'a NoteLine>) -> usize {
    lines.into_iter().take_while(|l| l.tied).count() + 1
}

fn height<'a>(lines: impl IntoIterator<Item = &'a NoteLine>) -> f32 {
    lines.into_iter().map(|l| l.height).sum()
}

/// While a footnote is set apart, what there is of it.
#[derive(Default)]
struct Apart {
    /// Where its lines start: how high, and in the page's content.
    lines: Vec<(f32, usize)>,
    /// Those tied to the next.
    tied: Vec<usize>,
    places: Vec<(Dest, f32)>,
}

struct Layout {
    size: (f32, f32),
    pages: Vec<Page>,
    page: Page,
    /// The top of the next line, in points from the page's bottom.
    y: f32,
    /// How low on the page text goes: above its footnotes.
    bottom: f32,
    /// The size of text, and of code: smaller in footnotes.
    body: f32,
    mono: f32,
    /// The column text is set in.
    left: f32,
    right: f32,
    decos: Vec<Deco>,
    /// A list item's marker, drawn beside the next line: its text and the
    /// right edge to set it against.
    marker: Option<(Vec<Word>, f32)>,
    /// Whether paragraphs are in a tight list's item: no space after them.
    tight: bool,
    /// Room the next line set takes above it, kept with it on its page: a
    /// tinted callout's room above its heading.
    lead: f32,
    /// The room asked under the text set now, for what stays with it.
    under: f32,
    /// The footnotes of such text that go at the page's foot once that is
    /// there, and the room `bottom` leaves for their start.
    held: Vec<usize>,
    reserve: f32,
    /// Whether all its footnotes do, for those of the table under it.
    holds: bool,
    /// The faces text is set in.
    fonts: Fonts,
    /// The glyphs drawn so far, for the fonts to embed.
    used: Used,
    /// The headings so far, for the outline.
    marks: Vec<Mark>,
    /// The images drawn so far.
    images: Vec<ImageFile>,
    /// Where each anchor and footnote is: a page, counting from 0, and how
    /// high on it.
    places: HashMap<Dest, (usize, f32)>,
    /// Anchors that the next line or box will place.
    pending: Vec<Dest>,
    /// Links within the document, placed once everything is: the page they
    /// are on, their rectangle, where they go.
    internal: Vec<(usize, [f32; 4], Dest)>,
    /// The document's footnotes, the first numbered 1.
    notes: Vec<Vec<Block>>,
    /// The footnotes set so far, by number.
    placed: std::collections::HashSet<usize>,
    /// The lines of footnotes for this page's foot. Those it has no room for
    /// go on at the next one's.
    foot: VecDeque<NoteLine>,
    /// The footnotes set apart before the line referring to them is set, by
    /// number.
    ready: HashMap<usize, Vec<NoteLine>>,
    apart: Option<Apart>,
    /// The table of contents' entries, one for each mark.
    contents: Vec<Entry>,
    /// What no page can hold.
    problems: Vec<crate::Problem>,
}

impl Layout {
    fn new(size: (f32, f32)) -> Self {
        Self {
            size,
            pages: Vec::new(),
            page: Page::default(),
            y: size.1 - MARGIN_Y,
            bottom: MARGIN_Y,
            body: BODY,
            mono: CODE,
            left: MARGIN_X,
            right: size.0 - MARGIN_X,
            decos: Vec::new(),
            marker: None,
            tight: false,
            lead: 0.0,
            under: 0.0,
            held: Vec::new(),
            reserve: 0.0,
            holds: false,
            fonts: Fonts::default(),
            used: Used::default(),
            marks: Vec::new(),
            images: Vec::new(),
            places: HashMap::new(),
            pending: Vec::new(),
            internal: Vec::new(),
            notes: Vec::new(),
            placed: Default::default(),
            foot: VecDeque::new(),
            ready: HashMap::new(),
            apart: None,
            contents: Vec::new(),
            problems: Vec::new(),
        }
    }

    fn top(&self) -> f32 {
        self.size.1 - MARGIN_Y
    }

    fn new_page(&mut self) {
        let n = self.pages.len() + 1;
        let number = word(&self.fonts, &n.to_string(), Style::new(Font::Regular, 9.0));
        let width = number.width;
        self.draw_words(&[number], (self.size.0 - width) / 2.0, MARGIN_Y / 2.0);
        self.set_held();
        self.draw_foot();
        self.pages.push(std::mem::take(&mut self.page));
        self.y = self.top();
        self.hold_foot(0.0);
    }

    /// Whether anything is on the page, footnotes included.
    fn started(&self) -> bool {
        self.y < self.top() || !self.foot.is_empty()
    }

    /// The room of a page without footnotes.
    fn page_room(&self) -> f32 {
        self.top() - MARGIN_Y
    }

    /// Keeps room for the page's footnotes. If some of them must go on on the
    /// next page, no more text goes on this one than `keep` has room for.
    fn hold_foot(&mut self, keep: f32) {
        let room = self.y - MARGIN_Y - FOOT_GAP;
        self.reserve = 0.0;
        self.bottom = match height(&self.foot) {
            _ if self.foot.is_empty() => MARGIN_Y,
            height if fits(height, room) => MARGIN_Y + FOOT_GAP + height,
            _ if keep > 0.0 => self.y - keep - SLACK,
            _ => self.y,
        };
    }

    /// Whether some of the page's footnotes go on on the next.
    fn goes_on(&self) -> bool {
        !self.foot.is_empty() && !fits(height(&self.foot), self.bottom - MARGIN_Y - FOOT_GAP)
    }

    /// Draws the footnotes there is room for at the page's foot, under a
    /// short rule.
    fn draw_foot(&mut self) {
        let mut count = fitting(&self.foot, self.y - MARGIN_Y - FOOT_GAP);
        if count == 0 && !self.foot.is_empty() && self.y >= self.top() {
            // No page has more room: what doesn't fit here is a problem noted.
            count = first_tied(&self.foot);
        }
        let lines: Vec<NoteLine> = self.foot.drain(..count).collect();
        if lines.is_empty() {
            return;
        }
        let page = self.pages.len();
        let mut top = MARGIN_Y + height(&lines);
        self.rule(MARGIN_X, MARGIN_X + 120.0, top + FOOT_GAP / 2.0, 0.5);
        for line in lines {
            let up = top - line.top;
            let _ = write!(self.page.content, "q 1 0 0 1 0 {} cm\n{}Q\n", num(up), line.content);
            let moved = |[x0, y0, x1, y1]: [f32; 4]| [x0, y0 + up, x1, y1 + up];
            self.page.links.extend(line.links.into_iter().map(|l| Link { rect: moved(l.rect), ..l }));
            self.internal.extend(line.internal.into_iter().map(|(rect, dest)| (page, moved(rect), dest)));
            for (dest, y) in line.places {
                self.places.entry(dest).or_insert((page, y + up));
            }
            top -= line.height;
        }
    }

    /// Footnote `n` set apart, across the page's column.
    fn note_lines(&mut self, n: usize) -> Vec<NoteLine> {
        let blocks = self.notes.get(n - 1).cloned().unwrap_or_default();
        let page = std::mem::take(&mut self.page);
        let saved = (self.y, self.bottom, self.left, self.right, self.tight, self.body, self.mono);
        let note = self.body * NOTE / BODY;
        let decos = std::mem::take(&mut self.decos);
        let marker = self.marker.take();
        let pending = std::mem::take(&mut self.pending);
        let internal = self.internal.len();
        (self.y, self.bottom, self.left, self.right, self.tight, self.body, self.mono) =
            (0.0, f32::NEG_INFINITY, MARGIN_X, self.size.0 - MARGIN_X, true, note, note * CODE / BODY);
        self.apart = Some(Apart::default());
        self.pending.push(Dest::Note(n));
        self.item(&format!("{n}."), &blocks, true);
        let end = self.y;
        let apart = self.apart.take().unwrap_or_default();
        let mut internal = self.internal.split_off(internal);
        let mut set = std::mem::replace(&mut self.page, page);
        (self.y, self.bottom, self.left, self.right, self.tight, self.body, self.mono) = saved;
        (self.decos, self.marker, self.pending) = (decos, marker, pending);

        // What is on a line is under its top; the last first.
        let mut places = apart.places;
        let mut foot = end;
        let mut lines = Vec::new();
        for (i, &(top, at)) in apart.lines.iter().enumerate().rev() {
            let middle = |rect: &[f32; 4]| (rect[1] + rect[3]) / 2.0;
            lines.push(NoteLine {
                top,
                height: top - foot,
                tied: apart.tied.contains(&i),
                content: set.content.split_off(if i == 0 { 0 } else { at }),
                links: set.links.extract_if(.., |l| i == 0 || middle(&l.rect) < top).collect(),
                internal: internal
                    .extract_if(.., |(_, rect, _)| i == 0 || middle(rect) < top)
                    .map(|(_, rect, dest)| (rect, dest))
                    .collect(),
                places: places.extract_if(.., |(_, y)| i == 0 || *y <= top).collect(),
            });
            foot = top;
        }
        lines.reverse();
        // Two lines too high for that, of tall formulas, aren't kept together.
        for i in 1..lines.len() {
            let together = lines[i - 1].height + lines[i].height;
            lines[i - 1].tied &= together <= self.page_room() / 4.0;
        }
        lines
    }

    /// The footnotes `words` refer to that are on no page yet, each now set
    /// apart.
    fn new_notes(&mut self, words: &[Word]) -> Vec<usize> {
        let mut out = Vec::new();
        if self.apart.is_some() {
            return out;
        }
        for run in words.iter().flat_map(|w| &w.parts) {
            if let &Some(Dest::Note(n)) = &run.style.link
                && (1..=self.notes.len()).contains(&n)
                && !self.placed.contains(&n)
                && !out.contains(&n)
            {
                out.push(n);
                if !self.ready.contains_key(&n) {
                    let lines = self.note_lines(n);
                    self.ready.insert(n, lines);
                }
            }
        }
        out
    }

    /// The room `notes` need at the foot of a page with what is `over` high and
    /// must be there: that of those which a page with room for `page` can hold
    /// whole with it, the first ones, and of the start of the next if it can or
    /// if that is the first. And how many are whole, and how many start; the
    /// rest go on on the next pages.
    fn notes_room(&self, notes: &[usize], over: f32, page: f32) -> (f32, usize, usize) {
        let mut whole = 0.0;
        for (i, lines) in notes.iter().filter_map(|n| self.ready.get(n)).enumerate() {
            let with = |lines| whole + height(lines);
            if !fits(over + FOOT_GAP + with(&lines[..]), page) {
                let start = with(&lines[..first_tied(lines).min(lines.len())]);
                let starts = i == 0 || fits(over + FOOT_GAP + start, page);
                return if starts { (start, i, i + 1) } else { (whole, i, i) };
            }
            whole = with(lines);
        }
        (whole, notes.len(), notes.len())
    }

    /// The room more footnotes, `height` high, take at this page's foot:
    /// with the space above them, if they are its first.
    fn foot_room(&self, height: f32) -> f32 {
        if height == 0.0 || !self.foot.is_empty() { height } else { height + FOOT_GAP }
    }

    /// Sets `notes` at this page's foot, and on at the next ones' if they
    /// have no room there, under what is on the page now and `keep` more.
    fn set_notes(&mut self, notes: &[usize], keep: f32) {
        if notes.is_empty() {
            return;
        }
        let goes_on = self.goes_on();
        for n in notes {
            self.placed.insert(*n);
            let lines = self.ready.remove(n).unwrap_or_default();
            if lines.iter().any(|l| !fits(l.height, self.page_room() - FOOT_GAP)) {
                self.problem(crate::Problem::NoteTooTall { note: *n });
            }
            self.foot.extend(lines);
        }
        if !goes_on {
            self.hold_foot(keep);
        }
    }

    /// The footnotes held, which are then no more, nor is room kept for them.
    fn take_held(&mut self) -> Vec<usize> {
        self.bottom -= std::mem::take(&mut self.reserve);
        let mut held = std::mem::take(&mut self.held);
        held.retain(|n| !self.placed.contains(n));
        held
    }

    /// Sets the footnotes held at this page's foot; not from within another.
    fn set_held(&mut self) {
        if self.apart.is_some() {
            return;
        }
        let held = self.take_held();
        self.set_notes(&held, 0.0);
    }

    /// Notes `problem`, once.
    fn problem(&mut self, problem: crate::Problem) {
        if !self.problems.contains(&problem) {
            self.problems.push(problem);
        }
    }

    /// The pages, the fonts they show, and the characters no font has. A
    /// link to a place that isn't there is left out.
    fn finish(mut self) -> Result<Finished, FontError> {
        self.new_page();
        while !self.foot.is_empty() {
            self.new_page();
        }
        for (page, rect, dest) in std::mem::take(&mut self.internal) {
            if let (Some(&(to, y)), Some(p)) = (self.places.get(&dest), self.pages.get_mut(page)) {
                p.links.push(Link { rect, target: Target::Place { page: to, y } });
            }
        }
        self.fonts.check(&self.used)?;
        let files = self.used.files(&self.fonts)?;
        Ok((self.pages, files, self.used.missing().to_vec()))
    }

    /// Takes `h` points of the page for a line or a box, starting a page
    /// if they don't fit; returns the top of the space taken.
    fn advance(&mut self, h: f32) -> f32 {
        self.make_room(h);
        self.take(h)
    }

    /// Starts a page if this one has no room for `h` points; or more, while
    /// the footnotes that go on leave no room for them.
    fn make_room(&mut self, h: f32) {
        while self.y - h < self.bottom && self.started() {
            self.new_page();
        }
    }

    /// Takes `h` points of this page, whether or not they fit; returns the
    /// top of the space taken.
    fn take(&mut self, h: f32) -> f32 {
        let top = self.y;
        if let Some(apart) = &mut self.apart
            && h > 0.0
        {
            apart.lines.push((top, self.page.content.len()));
        }
        for dest in std::mem::take(&mut self.pending) {
            match (&mut self.apart, dest) {
                (Some(apart), dest) => apart.places.push((dest, top)),
                (None, Dest::Heading(n)) => (self.marks[n].page, self.marks[n].y) = (self.pages.len(), top),
                (None, dest) => {
                    self.places.entry(dest).or_insert((self.pages.len(), top));
                }
            }
        }
        self.y -= h;
        for d in self.decos.clone() {
            self.rect(d.x, self.y, d.width, h, d.color);
        }
        top
    }

    /// Space between blocks; none at a page's top. What starts after it may
    /// yet go to another page, so no place is here.
    fn gap(&mut self, h: f32) {
        if self.y >= self.top() {
            return;
        }
        if self.y - h < self.bottom {
            self.new_page();
        } else {
            let pending = std::mem::take(&mut self.pending);
            self.take(h);
            self.pending = pending;
        }
    }

    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: [u8; 3]) {
        let _ = writeln!(self.page.content, "{} rg {} {} {} {} re f", rgb(color), num(x), num(y), num(w), num(h));
    }

    fn rule(&mut self, x0: f32, x1: f32, y: f32, width: f32) {
        let _ = writeln!(self.page.content, "0 G {} w {} {} m {} {} l S", num(width), num(x0), num(y), num(x1), num(y));
    }

    fn blocks(&mut self, blocks: &[Block]) {
        let mut rest = blocks;
        while !rest.is_empty() {
            let over = |b: &&Block| matches!(b, Block::Heading { .. } | Block::Anchor(_));
            let (headings, after) = rest.split_at(rest.iter().take_while(over).count());
            rest = after;
            match after.split_first() {
                Some((Block::Table(table), after)) => {
                    self.headed_table(headings, table);
                    self.set_held();
                    rest = after;
                }
                Some((b, after)) if headings.is_empty() => {
                    self.block(b);
                    rest = after;
                }
                _ => headings.iter().for_each(|b| self.block(b)),
            }
        }
    }

    /// The space over `b`, if it is a heading.
    fn space_over(&self, b: &Block) -> Option<f32> {
        if let Block::Heading { level, .. } = b { Some(heading_size(*level, self.body) * 0.8) } else { None }
    }

    /// How high `headings` are, one after another, with the space between
    /// them and under the last, but for their footnotes; and their words,
    /// which refer to those.
    fn headings_height(&self, headings: &[Block]) -> (f32, Vec<Word>) {
        let (mut height, mut all) = (0.0, Vec::new());
        for b in headings {
            let Block::Heading { level, content } = b else { continue };
            let size = heading_size(*level, self.body);
            let mut words = Words::new(&self.fonts);
            inlines(content, &Style::new(Font::Bold, size), &mut words);
            let lines = wrap(&words.out, self.right - self.left);
            let text = lines.iter().map(|l| line_height(l, size).0).sum::<f32>().max(size * LEADING);
            height += if height > 0.0 { size * 0.8 } else { 0.0 };
            height += text + size * 0.4;
            all.append(&mut words.out);
        }
        (height, all)
    }

    fn block(&mut self, b: &Block) {
        self.set_block(b);
        // What a heading stays with is there.
        if !matches!(b, Block::Heading { .. } | Block::Anchor(_)) {
            self.set_held();
        }
    }

    fn set_block(&mut self, b: &Block) {
        match b {
            Block::Paragraph(content) => {
                let mut words = Words::new(&self.fonts);
                inlines(content, &Style::new(Font::Regular, self.body), &mut words);
                self.set(&words.out, self.body, Align::Left, true);
                self.gap(if self.tight { 0.0 } else { GAP });
            }
            Block::Heading { level, content } => {
                let size = heading_size(*level, self.body);
                self.gap(size * 0.8);
                // A heading stays with the lines after it.
                self.make_room(size * LEADING + 3.0 * self.body * LEADING);
                // A heading in a note is no mark of the outline.
                if self.apart.is_none() {
                    // Its footnotes may yet send it to another page.
                    self.pending.push(Dest::Heading(self.marks.len()));
                    self.marks.push(Mark { level: *level, title: plain(content), page: 0, y: 0.0 });
                }
                self.leading(content, &Style::new(Font::Bold, size), size * 0.4);
                self.gap(size * 0.4);
            }
            Block::Figure { path, image, width, height, caption } => {
                match image.as_deref().and_then(crate::image::read) {
                    Some(file) => self.picture(file, *width, *height),
                    // A figure without its image shows where it is.
                    None => {
                        self.text_line(&format!("[{path}]"), &Style::new(Font::Mono, self.mono), Align::Center);
                    }
                }
                self.paragraph(caption, &Style::new(Font::Regular, self.body), Align::Center);
                self.gap(GAP);
            }
            Block::Chart { chart, caption } => {
                self.chart(chart);
                self.paragraph(caption, &Style::new(Font::Regular, self.body), Align::Center);
                self.gap(GAP);
            }
            Block::Code(code) => self.code(code),
            Block::Math { formula: Formula::Set(math), number } => self.display(math, number.as_deref()),
            Block::Math { formula: Formula::Written(source), number } => {
                let mut words = Words::new(&self.fonts);
                words
                    .text(&source.split_whitespace().collect::<Vec<_>>().join(" "), &Style::new(Font::Mono, self.body));
                let baseline = self.lines(&words.out, self.body, Align::Center);
                if let Some(n) = number {
                    let number = word(&self.fonts, n, Style::new(Font::Regular, self.body));
                    let x = self.right - number.width;
                    self.draw_words(&[number], x, baseline);
                }
                self.gap(GAP);
            }
            Block::Quote(inner) => {
                self.indented(Some(Deco { x: self.left, width: 2.0, color: [191; 3] }), 12.0, inner);
                self.gap(GAP);
            }
            Block::List { tight, items } => {
                for (marker, blocks) in items {
                    self.item(marker, blocks, *tight);
                }
                self.gap(GAP);
            }
            Block::Definitions(items) => {
                for (term, defs) in items {
                    self.leading(term, &Style::new(Font::Bold, self.body), 0.0);
                    for def in defs {
                        self.indented(None, INDENT, def);
                    }
                }
            }
            Block::Table(table) => self.headed_table(&[], table),
            Block::Callout { heading, blocks, bar, background } => self.callout(heading, blocks, *bar, *background),
            Block::Rule => {
                self.gap(GAP);
                let top = self.advance(GAP);
                self.rule(self.left, self.right, top - GAP / 2.0, 0.5);
                self.gap(GAP);
            }
            Block::PageBreak => {
                if self.y < self.top() {
                    self.new_page();
                }
            }
            Block::Anchor(name) => self.pending.push(Dest::Anchor(name.clone())),
        }
    }

    /// A callout: `heading` and `blocks` beside a `bar`, on `background` if
    /// it has one, which leaves room around them. Its blocks are spaced as
    /// their own, not as a tight list around it.
    fn callout(&mut self, heading: &[Inline], blocks: &[Block], bar: [u8; 3], background: Option<[u8; 3]>) {
        self.gap(GAP);
        let (left, right, decos) = (self.left, self.right, self.decos.len());
        let tight = std::mem::replace(&mut self.tight, false);
        self.decos.extend(background.map(|color| Deco { x: left, width: right - left, color }));
        self.decos.push(Deco { x: left, width: 2.0, color: bar });
        self.left += CALLOUT_PAD;
        if background.is_some() {
            self.right -= CALLOUT_PAD;
            self.lead = GAP;
        }
        self.leading(heading, &Style::new(Font::Bold, self.body), 0.0);
        self.blocks(blocks);
        if background.is_some() && blocks.is_empty() {
            // The room below that blocks would leave after them.
            self.gap(GAP);
        }
        (self.left, self.right, self.tight) = (left, right, tight);
        self.decos.truncate(decos);
        self.gap(GAP);
    }

    /// `blocks` moved `by` points right, with `deco` along their left.
    fn indented(&mut self, deco: Option<Deco>, by: f32, blocks: &[Block]) {
        let left = self.left;
        self.decos.extend(deco);
        self.left += by;
        self.blocks(blocks);
        self.left = left;
        if deco.is_some() {
            self.decos.pop();
        }
    }

    fn item(&mut self, marker: &str, blocks: &[Block], tight: bool) {
        let mut words = Words::new(&self.fonts);
        words.text(marker, &Style::new(Font::Regular, self.body));
        self.marker = Some((words.out, self.left + INDENT - 5.0));
        let outer = std::mem::replace(&mut self.tight, tight);
        self.indented(None, INDENT, blocks);
        self.tight = outer;
        if self.marker.is_some() {
            // An empty item.
            self.lines(&[], self.body, Align::Left);
        }
    }

    /// The table of contents: `heading`, then an entry for each of
    /// `headings`, indented by level, and a new page. Their page numbers
    /// come once the text is set.
    fn contents(&mut self, heading: &str, headings: &[(u8, &[Inline])]) {
        if headings.is_empty() {
            return;
        }
        let size = 18.0 * self.body / BODY;
        self.text_line(heading, &Style::new(Font::Bold, size), Align::Left);
        self.gap(size * 0.4);
        let (left, right) = (self.left, self.right);
        for (level, content) in headings {
            // Room on the right for the page number.
            self.left = left + f32::from(level.clamp(&1, &6) - 1) * INDENT;
            self.right = right - 3.0 * self.body;
            // A note's number is for the heading itself.
            let content: Vec<Inline> = content.iter().filter(|i| !matches!(i, Inline::Note(_))).cloned().collect();
            let mut words = Words::new(&self.fonts);
            inlines(&content, &Style::new(Font::Regular, self.body), &mut words);
            let end = self.left + wrap(&words.out, self.right - self.left).last().map_or(0.0, |l| line_width(l));
            let baseline = self.set(&words.out, self.body, Align::Left, false);
            self.contents.push(Entry { page: self.pages.len(), baseline, end });
        }
        (self.left, self.right) = (left, right);
        if self.y < self.top() {
            self.new_page();
        }
    }

    /// Gives the table of contents' entries their page numbers, after a
    /// line of dots, and links them to their headings.
    fn number_contents(&mut self) {
        let size = self.body;
        let style = Style::new(Font::Regular, size);
        let dots = self.fonts.width(Font::Regular, ". ", size);
        for (entry, mark) in std::mem::take(&mut self.contents).into_iter().zip(self.marks.clone()) {
            let Some(page) = self.pages.get_mut(entry.page) else { continue };
            std::mem::swap(&mut self.page, page);
            let number = word(&self.fonts, &(mark.page + 1).to_string(), style.clone());
            let x = MARGIN_X + (self.size.0 - 2.0 * MARGIN_X) - number.width;
            let room = x - entry.end - size;
            if room > dots {
                let n = (room / dots) as usize;
                let mut leader = Words::new(&self.fonts);
                leader.text(&vec!["."; n].join(" "), &style);
                self.draw_words(&leader.out, x - size * 0.5 - line_width(&leader.out), entry.baseline);
            }
            self.draw_words(&[number], x, entry.baseline);
            let rect = [MARGIN_X, entry.baseline - size * 0.25, x + size * 2.0, entry.baseline + size * 0.9];
            self.page.links.push(Link { rect, target: Target::Place { page: mark.page, y: mark.y } });
            std::mem::swap(&mut self.page, &mut self.pages[entry.page]);
        }
    }

    /// The footnotes no page's text refers to, only other footnotes, after
    /// the text.
    fn leftover_notes(&mut self) {
        self.set_held();
        let left: Vec<usize> = (1..=self.notes.len()).filter(|n| !self.placed.contains(n)).collect();
        if left.is_empty() {
            return;
        }
        self.gap(2.0 * GAP);
        let top = self.advance(GAP);
        self.rule(self.left, self.left + 120.0, top - GAP / 2.0, 0.5);
        for n in left {
            // One before it may have set it at the foot.
            if !self.placed.insert(n) {
                continue;
            }
            self.pending.push(Dest::Note(n));
            let blocks = self.notes[n - 1].clone();
            self.item(&format!("{n}."), &blocks, false);
        }
    }

    /// Draws an image, centered: its pixels at 96 an inch, made smaller to
    /// fit the column, and a page with a caption under it. A size that isn't
    /// finite and positive is no size. Sizes are scaled in `f64`, where no
    /// `f32` size overflows.
    fn picture(&mut self, file: ImageFile, width: Option<Length>, height: Option<Length>) {
        let (w, h) = (f64::from(file.width) * 0.75, f64::from(file.height) * 0.75);
        // Nesting deep enough leaves no room in the column, not less than none.
        let column = f64::from(self.right - self.left).max(0.0);
        let length = |l: Option<Length>| {
            let l = match l? {
                Length::Points(p) => f64::from(p),
                Length::Percent(p) => f64::from(p) / 100.0 * column,
            };
            (l.is_finite() && l > 0.0).then_some(l)
        };
        let (w, h) = match (length(width), length(height)) {
            (Some(sw), Some(sh)) => (sw, sh),
            (Some(sw), None) => (sw, h * sw / w),
            (None, Some(sh)) => (w * sh / h, sh),
            (None, None) => (w, h),
        };
        let room = f64::from(room(self.size, self.body));
        let scale = (column / w).min(room / h).min(1.0);
        let (w, h) = ((w * scale) as f32, (h * scale) as f32);
        let top = self.advance(h);
        let x = (self.left + self.right - w) / 2.0;
        self.images.push(file);
        let n = self.images.len();
        let _ = writeln!(self.page.content, "q {} 0 0 {} {} {} cm /Im{n} Do Q", num(w), num(h), num(x), num(top - h));
        self.gap(GAP / 2.0);
    }

    /// A chart, laid out as on the page, and made smaller as a whole, text
    /// and all, in a column narrower than the page's (a callout's): by as
    /// much as the column is, so that it is the same part of its column,
    /// as the editor shows it.
    fn chart(&mut self, chart: &crate::doc::Chart) {
        use crate::chart::{Ink, Item, Seg};
        let drawing = crate::chart::draw(&self.fonts, chart, self.size, self.body);
        let (w, h) = (drawing.width, drawing.height);
        let (column, page_column) = ((self.right - self.left).max(0.0), self.size.0 - 2.0 * MARGIN_X);
        let s = if page_column > 0.0 { (column / page_column).min(1.0) } else { 0.0 };
        let top = self.advance(h * s);
        let left = (self.left + self.right - w * s) / 2.0;
        // The drawing's points are down from its top left.
        let at = |x: f32, y: f32| format!("{} {}", num(left + x * s), num(top - y * s));
        let path = |segs: &[Seg]| {
            let mut out = String::new();
            for seg in segs {
                let _ = match *seg {
                    Seg::Move(x, y) => write!(out, "{} m ", at(x, y)),
                    Seg::Line(x, y) => write!(out, "{} l ", at(x, y)),
                    Seg::Curve([x1, y1, x2, y2, x, y]) => write!(out, "{} {} {} c ", at(x1, y1), at(x2, y2), at(x, y)),
                    Seg::Close => write!(out, "h "),
                };
            }
            out
        };
        let ink = |ink: Ink| match ink {
            Ink::Text => [0; 3],
            Ink::Grid => [217; 3],
            Ink::Color(c) => c,
        };
        self.page.content.push_str("q 1 j 1 J\n");
        for item in &drawing.items {
            match item {
                Item::Fill(segs, i) => {
                    let _ = writeln!(self.page.content, "{} rg {}f", rgb(ink(*i)), path(segs));
                }
                Item::Stroke(segs, width, i) => {
                    let (color, width) = (rgb(ink(*i)), num(width * s));
                    let _ = writeln!(self.page.content, "{color} RG {width} w {}S", path(segs));
                }
                Item::Text { x, y, size, text, up } => {
                    let word = word(&self.fonts, text, Style::new(Font::Regular, size * s));
                    if *up {
                        let _ = writeln!(self.page.content, "q 0 1 -1 0 {} cm", at(*x, *y));
                        self.draw_words(&[word], 0.0, 0.0);
                        self.page.content.push_str("\nQ\n");
                    } else {
                        let (px, py) = (left + x * s, top - y * s);
                        self.draw_words(&[word], px, py);
                        self.page.content.push('\n');
                    }
                }
            }
        }
        self.page.content.push_str("Q\n");
        self.gap(GAP / 2.0);
    }

    fn code(&mut self, code: &str) {
        let style = Style::new(Font::Mono, self.mono);
        let pad = 6.0;
        let columns =
            (((self.right - self.left - 2.0 * pad) / self.fonts.width(Font::Mono, " ", self.mono)) as usize).max(1);
        self.gap(GAP / 2.0);
        // The padding stays with the lines it pads, on their page.
        self.make_room(pad / 2.0 + self.mono * LEADING);
        self.decos.push(Deco { x: self.left, width: self.right - self.left, color: [242; 3] });
        self.advance(pad / 2.0);
        for line in code.lines() {
            let chars: Vec<char> = line.replace('\t', "    ").chars().collect();
            for chunk in chars.chunks(columns).chain(chars.is_empty().then_some(&[][..])) {
                let text: String = chunk.iter().collect();
                let w = word(&self.fonts, &text, style.clone());
                let top = self.advance(self.mono * LEADING);
                self.draw_marker(top - self.mono * LEADING + self.mono * 0.3);
                self.draw_words(&[w], self.left + pad, top - self.mono * LEADING + self.mono * 0.3);
            }
        }
        if self.y - pad / 2.0 >= self.bottom {
            self.advance(pad / 2.0);
        }
        self.decos.pop();
        self.gap(GAP);
    }

    fn paragraph(&mut self, content: &[Inline], style: &Style, align: Align) {
        let mut words = Words::new(&self.fonts);
        inlines(content, style, &mut words);
        self.lines(&words.out, style.size, align);
    }

    /// Sets `content` as [`Self::paragraph`] does, over what it stays with,
    /// `gap` under it.
    fn leading(&mut self, content: &[Inline], style: &Style, gap: f32) {
        let under = std::mem::replace(&mut self.under, gap + 3.0 * self.body * LEADING);
        self.paragraph(content, style, Align::Left);
        self.under = under;
    }

    /// Plain `text`, not Rin, on lines of its own.
    fn text_line(&mut self, text: &str, style: &Style, align: Align) {
        let mut words = Words::new(&self.fonts);
        words.text(text, style);
        self.lines(&words.out, style.size, align);
    }

    /// Sets `words` on lines in the column; `size` is the text's size, which
    /// a bigger run on a line makes taller. Returns the last line's baseline.
    fn lines(&mut self, words: &[Word], size: f32, align: Align) -> f32 {
        self.set(words, size, align, false)
    }

    /// Sets `words` as [`Self::lines`] does; `justify` fills each line to
    /// the column's width, but for the last and those a line break ends.
    /// No line is alone on a page: the first two start a page together, and
    /// the last two of four or more end one together.
    fn set(&mut self, words: &[Word], size: f32, align: Align, justify: bool) -> f32 {
        let width = self.right - self.left;
        let lines = wrap(words, width);
        let empty: &[Word] = &[];
        let mut baseline = self.y;
        let lines = if lines.is_empty() { vec![empty] } else { lines };
        // Each line's height, and how far its baseline is above its foot.
        let mut heights: Vec<(f32, f32)> = lines.iter().map(|l| line_height(l, size)).collect();
        heights[0].0 += std::mem::take(&mut self.lead);
        let n = lines.len();
        for (i, &line) in lines.iter().enumerate() {
            let ends_paragraph = lines.get(i + 1).is_none_or(|next| next.first().is_none_or(|w| w.newline));
            let stretch = if justify && !ends_paragraph { spread(line, width) } else { (0.0, false) };
            let (h, below) = heights[i];
            let together = (i == 0 && n >= 2) || (i == n.saturating_sub(2) && n >= 4);
            if together {
                self.make_room(h + heights[i + 1].0);
                if let Some(apart) = &mut self.apart {
                    apart.tied.push(apart.lines.len());
                }
            }
            let under = self.under;
            let rest = if under > 0.0 {
                heights[i + 1..].iter().map(|h| h.0).sum::<f32>() + under
            } else if together {
                heights[i + 1].0
            } else {
                0.0
            };
            let (notes, keep) = self.place(line, h, rest, under > 0.0);
            let top = self.take(h);
            self.set_notes(&notes, keep);
            baseline = top - h + below;
            self.draw_marker(baseline);
            let w = line_width(line);
            let x = match align {
                Align::Left => self.left,
                Align::Center => (self.left + self.right - w) / 2.0,
                Align::Right => self.right - w,
            };
            self.draw_stretched(line, x, baseline, stretch);
        }
        baseline
    }

    /// Starts a page if this one has no room for `line`, `h` high, and what it
    /// must have of its footnotes; and if they go on, for the `rest` that stays
    /// with it, if a page has that too. Returns those that go at the page's
    /// foot now, and the room to keep under the line for the rest. If it is
    /// `over` other blocks, those that go on are held for these.
    fn place(&mut self, line: &[Word], h: f32, rest: f32, over: bool) -> (Vec<usize>, f32) {
        if self.apart.is_some() {
            return (Vec::new(), 0.0);
        }
        let own = self.new_notes(line);
        if self.holds {
            self.make_room(h);
            self.held.extend(own);
            return (Vec::new(), 0.0);
        }
        loop {
            // Nor do those held give way to more than they left room for.
            if !self.held.is_empty() && self.y - h < self.bottom {
                self.new_page();
            }
            let bottom = self.bottom - self.reserve;
            // Those held stay on this page, under what is on it.
            let space = if self.foot.is_empty() { 0.0 } else { FOOT_GAP };
            let page = if self.held.is_empty() { self.page_room() } else { self.y - bottom + space };
            let mut notes = self.held.clone();
            notes.extend(own.iter().filter(|n| !self.held.contains(n)));
            let (mut foot, whole, _) = self.notes_room(&notes, h, page);
            let goes_on = whole < notes.len();
            let mut keep = 0.0;
            if goes_on {
                let (with, still, _) = self.notes_room(&notes, h + rest, page);
                if still == whole && fits(h + rest + FOOT_GAP + with, page) {
                    (foot, keep) = (with, rest);
                }
            }
            // Under a line whose footnote goes on, those of the rest follow it.
            let follows = self.goes_on() && self.y - h >= bottom;
            if !follows && self.y - h - keep - self.foot_room(foot) < bottom && self.started() {
                self.new_page();
                continue;
            }
            if let Some(&note) = notes.first()
                && !follows
                && !fits(h + self.foot_room(foot), self.y - bottom)
            {
                self.problem(crate::Problem::NoteTooTall { note });
            }
            self.take_held();
            if over && goes_on && !follows {
                (self.held, self.reserve) = (notes, self.foot_room(foot));
                self.bottom += self.reserve;
                return (Vec::new(), 0.0);
            }
            return (notes, keep);
        }
    }

    /// `math` displayed: centered on lines of its own, its number at the
    /// right.
    fn display(&mut self, math: &Math, number: Option<&str>) {
        let laid = math::lay_out(&self.fonts, math, self.body, true);
        let pad = self.body * 0.3;
        let (above, below) = (laid.ascent.max(self.body * 1.1), laid.descent.max(self.body * 0.3));
        let top = self.advance(pad + above + below + pad);
        let baseline = top - pad - above;
        self.draw_marker(baseline);
        let x = (self.left + self.right - laid.width) / 2.0;
        self.draw_formula(&laid, x, baseline, None);
        if let Some(n) = number {
            let number = word(&self.fonts, n, Style::new(Font::Regular, self.body));
            let x = self.right - number.width;
            // By the middle of a formula of lines.
            let middle = match math {
                Math::Lines(_) | Math::Aligned(_) => (laid.ascent - laid.descent) / 2.0 - self.body * 0.25,
                _ => 0.0,
            };
            self.draw_words(&[number], x, baseline + middle);
        }
        self.gap(GAP);
    }

    /// Draws `laid` with its baseline's left end at `x`, `y`.
    fn draw_formula(&mut self, laid: &Laid, x: f32, y: f32, color: Option<[u8; 3]>) {
        let _ = write!(self.page.content, "{} rg BT", rgb(color.unwrap_or_default()));
        let mut current = None;
        for item in &laid.items {
            let Item::Glyph { x: gx, y: gy, size, font, glyph } = item else { continue };
            if current != Some((*font, *size)) {
                let _ = write!(self.page.content, " /{} {} Tf", font.resource(), num(*size));
                current = Some((*font, *size));
            }
            let code = self.used.code(&self.fonts, *font, glyph).to_be_bytes();
            let _ = write!(self.page.content, " 1 0 0 1 {} {} Tm {} Tj", num(x + gx), num(y + gy), hex(&code));
        }
        self.page.content.push_str(" ET\n");
        for item in &laid.items {
            if let Item::Rule { x: rx, y: ry, width, height } = item {
                let rect = [x + rx, y + ry, *width, *height].map(num).join(" ");
                let _ = writeln!(self.page.content, "{rect} re f");
            }
        }
    }

    fn draw_marker(&mut self, baseline: f32) {
        if let Some((words, right)) = self.marker.take() {
            self.draw_words(&words, right - line_width(&words), baseline);
        }
    }

    fn draw_words(&mut self, words: &[Word], x: f32, baseline: f32) {
        self.draw_stretched(words, x, baseline, (0.0, false));
    }

    /// Draws `words` with each space `stretch.0` points wider, or each gap
    /// between them if `stretch.1`.
    fn draw_stretched(&mut self, words: &[Word], mut x: f32, baseline: f32, stretch: (f32, bool)) {
        for (i, w) in words.iter().enumerate() {
            if i > 0 {
                x += w.space;
                if w.space > 0.0 || stretch.1 {
                    x += stretch.0;
                }
            }
            // A word a space follows ends with it, so that the text copies
            // with the space; the next word is drawn where it goes, whatever
            // the space's width.
            let spaced = words.get(i + 1).is_some_and(|next| next.space > 0.0);
            for (j, run) in w.parts.iter().enumerate() {
                x += self.draw_run(run, x, baseline, spaced && j + 1 == w.parts.len());
            }
        }
    }

    /// Draws `run` with its baseline at `y`, and then a space if `space`;
    /// returns the run's width.
    fn draw_run(&mut self, run: &Run, x: f32, y: f32, space: bool) -> f32 {
        let glyphs = match &run.shown {
            Shown::Glyphs(glyphs) => glyphs,
            Shown::Formula(laid) => {
                let y = y + run.style.rise;
                self.draw_formula(laid, x, y, run.style.color);
                if space {
                    // Copied, it is followed by a space too.
                    let font = Font::Regular;
                    let code = self.used.code(&self.fonts, font, &self.fonts.space(font)).to_be_bytes();
                    let at = format!("{} {}", num(x + laid.width), num(y));
                    let size = num(run.style.size);
                    let _ = writeln!(
                        self.page.content,
                        "BT /{} {size} Tf 1 0 0 1 {at} Tm {} Tj ET",
                        font.resource(),
                        hex(&code)
                    );
                }
                if let Some(dest) = &run.style.link {
                    let rect = [x, y - laid.descent, x + laid.width, y + laid.ascent];
                    match dest {
                        Dest::Url(url) => self.page.links.push(Link { rect, target: Target::Url(url.clone()) }),
                        dest => self.internal.push((self.pages.len(), rect, dest.clone())),
                    }
                }
                return laid.width;
            }
        };
        let style = &run.style;
        let size = style.size;
        let width = run.width();
        let y = y + style.rise;
        if let Some(bg) = style.background {
            self.rect(x, y - size * 0.25, width, size * 1.15, bg);
        }
        let font = style.font;
        let content = &mut self.page.content;
        let _ = write!(content, "{} rg BT /{} {} Tf", rgb(style.color.unwrap_or_default()), font.resource(), num(size));
        // Glyphs are shown in runs, each from where shaping puts it: the
        // font's own widths, adjusted by kerning. One drawn off its place,
        // like a combining mark, is shown on its own.
        let mut shown = Vec::new();
        let mut pen = x;
        let mut open = false;
        for g in &glyphs.glyphs {
            let code = self.used.code(&self.fonts, font, g).to_be_bytes();
            if g.offset == (0.0, 0.0) {
                if !open {
                    let _ = write!(content, " 1 0 0 1 {} {} Tm [", num(pen), num(y));
                    open = true;
                }
                shown.extend(code);
                let kern = self.fonts.advance(font, g.id) - g.advance;
                if kern.abs() >= 0.005 {
                    flush(content, &mut shown);
                    content.push_str(&num(kern));
                }
            } else {
                if open {
                    flush(content, &mut shown);
                    content.push_str("] TJ");
                    open = false;
                }
                let (dx, dy) = (g.offset.0 * size / 1000.0, g.offset.1 * size / 1000.0);
                let _ = write!(content, " 1 0 0 1 {} {} Tm {} Tj", num(pen + dx), num(y + dy), hex(&code));
            }
            pen += g.advance * size / 1000.0;
        }
        if space {
            if !open {
                let _ = write!(content, " 1 0 0 1 {} {} Tm [", num(pen), num(y));
                open = true;
            }
            shown.extend(self.used.code(&self.fonts, font, &self.fonts.space(font)).to_be_bytes());
        }
        if open {
            flush(content, &mut shown);
            content.push_str("] TJ");
        }
        content.push_str(" ET\n");
        if style.strike {
            let color = rgb(style.color.unwrap_or_default());
            let y = num(y + size * 0.3);
            let _ = writeln!(self.page.content, "{} RG 0.6 w {} {y} m {} {y} l S", color, num(x), num(x + width));
        }
        let rect = [x, y - size * 0.25, x + width, y + size * 0.9];
        match &style.link {
            Some(Dest::Url(url)) => self.page.links.push(Link { rect, target: Target::Url(url.clone()) }),
            Some(dest) => self.internal.push((self.pages.len(), rect, dest.clone())),
            None => {}
        }
        width
    }
}

/// Collects `inlines` into words, set in `style` and what they add.
fn inlines(inlines: &[Inline], style: &Style, out: &mut Words) {
    for i in inlines {
        match i {
            Inline::Text(t) => out.text(t, style),
            Inline::Break => out.line_break(),
            Inline::Math(Formula::Set(math)) => out.formula(math, style),
            Inline::Code(text) | Inline::Math(Formula::Written(text)) => {
                out.text(text, &Style { font: Font::Mono, size: style.size * 0.92, ..style.clone() })
            }
            Inline::Emph(c) => {
                let font = Font::styled(style.font.is_bold(), !style.font.is_italic());
                self::inlines(c, &Style { font, ..style.clone() }, out);
            }
            Inline::Strong(c) => {
                let font = Font::styled(true, style.font.is_italic());
                self::inlines(c, &Style { font, ..style.clone() }, out);
            }
            Inline::Strike(c) => self::inlines(c, &Style { strike: true, ..style.clone() }, out),
            Inline::Highlight(c) => self::inlines(c, &Style { background: Some(HIGHLIGHT), ..style.clone() }, out),
            Inline::Sub(c) => self::inlines(c, &style.shifted(false), out),
            Inline::Sup(c) => self::inlines(c, &style.shifted(true), out),
            Inline::Color { rgb, background, children } => {
                let style = if *background {
                    Style { background: Some(*rgb), ..style.clone() }
                } else {
                    Style { color: Some(*rgb), ..style.clone() }
                };
                self::inlines(children, &style, out);
            }
            Inline::Link { url, children } => {
                let style = Style { color: Some(LINK), link: Some(Dest::Url(url.clone())), ..style.clone() };
                self::inlines(children, &style, out);
            }
            // A reference reads as text, but goes where it refers.
            Inline::Ref { target, children } => {
                let style = Style { link: Some(Dest::Anchor(target.clone())), ..style.clone() };
                self::inlines(children, &style, out);
            }
            Inline::Note(n) => out.push(&n.to_string(), &Style { link: Some(Dest::Note(*n)), ..style.shifted(true) }),
        }
    }
}

/// Writes the glyph numbers in `shown`, if any, as a string to show.
fn flush(content: &mut String, shown: &mut Vec<u8>) {
    if !shown.is_empty() {
        content.push_str(&hex(shown));
        shown.clear();
    }
}

/// The text of `inlines`, without its styles; a footnote's number is left
/// out.
fn plain(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for i in inlines {
        match i {
            Inline::Text(t) | Inline::Code(t) | Inline::Math(Formula::Written(t)) => out.push_str(t),
            Inline::Math(Formula::Set(math)) => out.push_str(&math.text()),
            Inline::Break => out.push(' '),
            Inline::Emph(c)
            | Inline::Strong(c)
            | Inline::Strike(c)
            | Inline::Highlight(c)
            | Inline::Sub(c)
            | Inline::Sup(c) => out.push_str(&plain(c)),
            Inline::Color { children, .. } | Inline::Link { children, .. } | Inline::Ref { children, .. } => {
                out.push_str(&plain(children))
            }
            Inline::Note(_) => {}
        }
    }
    out
}

/// How tall a line of `words` is, its text `size` or bigger, and how far
/// its baseline is above its foot: room for its formulas, which may reach
/// higher or lower than text.
fn line_height(words: &[Word], size: f32) -> (f32, f32) {
    let runs = || words.iter().flat_map(|w| &w.parts);
    let biggest = runs().map(|r| r.style.size).fold(size, f32::max);
    let (mut above, mut below) = (biggest * LEADING - biggest * 0.3, biggest * 0.3);
    let mut taller = false;
    for run in runs() {
        if let Shown::Formula(laid) = &run.shown {
            let clear = run.style.size * 0.1;
            let (up, down) = (laid.ascent + run.style.rise + clear, laid.descent - run.style.rise + clear);
            taller |= up > above || down > below;
            (above, below) = (above.max(up), below.max(down));
        }
    }
    if taller { (above + below, below) } else { (biggest * LEADING, biggest * 0.3) }
}

/// `text` in `style` as one word.
fn word(fonts: &Fonts, text: &str, style: Style) -> Word {
    let parts = Run::split(fonts, text, &style);
    Word { width: parts.iter().map(Run::width).sum(), parts, space: 0.0, newline: false }
}

/// A color as PDF color components.
fn rgb(c: [u8; 3]) -> String {
    c.map(|v| num(f32::from(v) / 255.0)).join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<Word> {
        let mut w = Words::new(&Fonts::default());
        w.text(text, &Style::new(Font::Mono, 10.0));
        w.out
    }

    fn texts(lines: &[&[Word]]) -> Vec<String> {
        let line = |l: &[Word]| l.iter().map(|w| w.parts[0].text.clone()).collect::<Vec<_>>().join(" ");
        lines.iter().map(|l| line(l)).collect()
    }

    #[test]
    fn wraps_words_to_the_width() {
        // Noto Sans Mono at 10 points: 6 points a character.
        let w = words("aaa bbb ccc dddddddddd");
        assert_eq!(texts(&wrap(&w, 45.0)), ["aaa bbb", "ccc", "dddddddddd"]);
        assert_eq!(texts(&wrap(&w, 1000.0)), ["aaa bbb ccc dddddddddd"]);
    }

    #[test]
    fn breaks_lines_where_unicode_allows() {
        let w = words("well-known 漢字 a\u{a0}b");
        let parts: Vec<&str> = w.iter().map(|w| w.parts[0].text.as_str()).collect();
        assert_eq!(parts, ["well-", "known", "漢", "字", "a\u{a0}b"]);
        let spaces: Vec<f32> = w.iter().map(|w| w.space).collect();
        assert_eq!(spaces, [0.0, 0.0, 6.0, 0.0, 6.0], "no space after a hyphen or between ideographs");
        // Noto Sans Mono at 10 points: "well-known" is 60 points wide.
        assert_eq!(texts(&wrap(&w, 40.0))[0], "well-");
    }

    #[test]
    fn justifying_stretches_spaces_or_else_every_gap() {
        // Noto Sans Mono at 10 points: 6 points a character and a space.
        assert_eq!(spread(&words("aa bb cc"), 60.0), (6.0, false));
        // Ideographs come from Noto Serif CJK, a full em wide.
        assert_eq!(spread(&words("漢字"), 26.0), (6.0, true));
        assert_eq!(spread(&words("aa"), 60.0), (0.0, false), "one word stays at the left");
        assert_eq!(spread(&words("aaaaaaaaaaaaa"), 60.0), (0.0, false), "an overfull line stays");
    }

    /// The page a paragraph of `lines` full lines starts on, and how many
    /// pages are full after it, set with room left for `room` lines.
    fn pages_of(lines: usize, room: f32) -> (usize, usize) {
        let mut l = Layout::new(A4);
        l.y = MARGIN_Y + room * 10.0 * LEADING + 0.1;
        // Noto Sans Mono at 10 points: a word as wide as the column, nearly.
        let columns = ((l.right - l.left) / 6.0) as usize;
        let mut words = Words::new(&Fonts::default());
        words.text(&vec!["x".repeat(columns - 1); lines].join(" "), &Style::new(Font::Mono, 10.0));
        l.pending.push(Dest::Note(0));
        l.set(&words.out, 10.0, Align::Left, false);
        (l.places[&Dest::Note(0)].0, l.pages.len())
    }

    #[test]
    fn no_line_is_alone_on_a_page() {
        // One line of room: the first two lines start the next page.
        assert_eq!(pages_of(3, 1.0), (1, 1));
        // Three lines of room for four: two end this page, two start the next.
        assert_eq!(pages_of(4, 3.0), (0, 1));
        // Of three lines, two stay rather than leave one behind.
        assert_eq!(pages_of(3, 2.0), (0, 1));
        // A single line goes where it fits.
        assert_eq!(pages_of(1, 1.0), (0, 0));
    }

    /// A layout of `blocks`, with room for `room` lines of text, whose
    /// footnotes are each a line.
    fn laid_out(blocks: &[Block], notes: usize, room: f32) -> Layout {
        let mut l = Layout::new(A4);
        l.y = MARGIN_Y + room * BODY * LEADING + 0.1;
        l.notes = (1..=notes).map(|n| vec![Block::Paragraph(vec![Inline::Text(format!("Note {n}."))])]).collect();
        l.blocks(blocks);
        l.leftover_notes();
        l.new_page();
        l
    }

    fn noted(text: &str, n: usize) -> Block {
        Block::Paragraph(vec![Inline::Text(text.into()), Inline::Note(n)])
    }

    /// A link to a block goes to the page the block is on, not to the foot
    /// of the one it didn't fit on.
    #[test]
    fn a_link_goes_to_where_a_block_starts() {
        let cell = || crate::doc::Cell::Own { content: vec![Inline::Text("c".into())], columns: 1, rows: 1 };
        let table = |caption: Vec<Inline>| {
            let aligns = vec![crate::doc::Align::Left];
            Block::Table(crate::doc::Table {
                id: 0,
                aligns,
                headers: 1,
                rows: vec![vec![cell()], vec![cell()]],
                caption,
            })
        };
        let heading = Block::Heading { level: 1, content: vec![Inline::Text("H".into())] };
        for block in [table(Vec::new()), table(vec![Inline::Text("Cap".into())]), heading] {
            let text = Block::Paragraph(vec![Inline::Text("Text.".into())]);
            let l = laid_out(&[text, Block::Anchor("t".into()), block.clone()], 0, 3.0);
            assert_eq!(l.places[&Dest::Anchor("t".into())], (1, l.top()), "{block:?}");
        }
    }

    #[test]
    fn a_footnote_goes_at_the_foot_of_its_page() {
        let l = laid_out(&[noted("See", 1), noted("Again", 1)], 1, 40.0);
        let (page, y) = l.places[&Dest::Note(1)];
        assert_eq!(page, 0);
        assert!(y < MARGIN_Y + 2.0 * BODY * LEADING, "at the foot: {y}");
        assert_eq!(l.pages.len(), 1);
        assert_eq!(l.pages[0].content.matches(" cm\n").count(), 1, "set once");
        let foot = &l.pages[0].content[l.pages[0].content.find(" cm\n").unwrap()..];
        assert!(foot.contains(" 9 Tf") && !foot.contains(" 11 Tf"), "in smaller type");
    }

    #[test]
    fn a_line_without_room_for_its_footnote_takes_it_to_the_next_page() {
        let mut blocks = vec![Block::Anchor("p".into())];
        blocks.push(noted("See", 1));
        let l = laid_out(&blocks, 1, 1.5);
        assert_eq!(l.places[&Dest::Anchor("p".into())].0, 1);
        assert_eq!(l.places[&Dest::Note(1)].0, 1);
    }

    #[test]
    fn a_footnote_no_text_refers_to_comes_after_the_text() {
        let l = laid_out(&[noted("See", 1)], 2, 40.0);
        let (foot, end) = (l.places[&Dest::Note(1)], l.places[&Dest::Note(2)]);
        assert_eq!((foot.0, end.0), (0, 0));
        assert!(end.1 > foot.1, "the second, after the text, is above the first at the foot");
    }

    #[test]
    fn spaces_between_words_copy_as_spaces() {
        let mut l = Layout::new(A4);
        l.block(&Block::Paragraph(vec![Inline::Text("one two".into())]));
        let files = l.used.files(&Fonts::default()).unwrap();
        let spaces = files[0].text.iter().filter(|(_, t)| t == " ").count();
        assert_eq!(spaces, 1);
        assert_eq!(l.page.content.matches("] TJ").count(), 2, "the space ends the first word's glyphs");
    }

    /// A gray picture 200 pixels wide and 100 high.
    fn picture_file() -> ImageFile {
        ImageFile {
            width: 200,
            height: 100,
            color: "/DeviceGray",
            decode: None,
            jpeg: false,
            data: vec![0; 200 * 100],
            alpha: None,
        }
    }

    #[test]
    fn a_picture_takes_the_size_it_is_given_within_the_column() {
        let drawn = |width, height| {
            let mut l = Layout::new(A4);
            l.picture(picture_file(), width, height);
            let at = l.page.content.find(" cm /Im1").unwrap();
            let size: Vec<f32> = l.page.content[2..at].split(' ').map(|n| n.parse().unwrap()).collect();
            (size[0], size[3])
        };
        let column = A4.0 - 2.0 * MARGIN_X;
        assert_eq!(drawn(None, None), (150.0, 75.0), "its pixels at 96 an inch");
        assert_eq!(drawn(Some(Length::Points(60.0)), None), (60.0, 30.0));
        assert_eq!(drawn(None, Some(Length::Points(60.0))), (120.0, 60.0));
        assert_eq!(drawn(Some(Length::Points(10.0)), Some(Length::Points(20.0))), (10.0, 20.0));
        let half = drawn(Some(Length::Percent(50.0)), None).0;
        assert!((half - column / 2.0).abs() < 0.01, "{half}");
        let all = drawn(Some(Length::Percent(200.0)), None).0;
        assert!((all - column).abs() < 0.01, "no wider than the column: {all}");
        let (inf, nan) = (Some(Length::Points(f32::INFINITY)), Some(Length::Percent(f32::NAN)));
        assert_eq!(drawn(inf, nan), (150.0, 75.0), "a size that isn't finite is no size");
        let tall = drawn(None, Some(Length::Points(f32::MAX)));
        assert!(tall.0 > 0.0 && tall.1 > 0.0 && tall.1 < A4.1, "too large to scale in f32: {tall:?}");
    }

    #[test]
    fn a_picture_in_a_column_with_no_room_takes_none() {
        let mut l = Layout::new(A4);
        // Indented past the column's right edge, as deep nesting can.
        l.left = l.right + 10.0;
        let before = l.y;
        l.picture(picture_file(), None, None);
        assert!(l.y <= before, "the page goes on down, not back up: {} > {before}", l.y);
    }

    #[test]
    fn a_callout_is_drawn_in_its_colors() {
        let (bar, background) = ([37, 99, 235], [238, 243, 253]);
        let drawn = |background| {
            let text = |s: &str| vec![Inline::Text(s.into())];
            let callout = Block::Callout {
                heading: text("Note"),
                blocks: vec![Block::Paragraph(text("inside"))],
                bar,
                background,
            };
            laid_out(&[callout], 0, 40.0).pages.remove(0).content
        };
        let (bar, fill) = (format!("{} rg", rgb(bar)), format!("{} rg {} ", rgb(background), num(MARGIN_X)));
        let tinted = drawn(Some(background));
        let width = num(A4.0 - 2.0 * MARGIN_X);
        assert!(tinted.lines().any(|l| l.starts_with(&fill) && l.contains(&format!(" {width} "))), "the column wide");
        assert!(tinted.find(&fill) < tinted.find(&bar), "the bar over the background");
        assert_eq!(tinted.matches(&fill).count(), tinted.matches(&bar).count(), "the bar as tall as the background");
        let plain = drawn(None);
        assert!(plain.contains(&bar) && !plain.contains(&fill));
    }

    #[test]
    fn a_chart_in_a_callout_is_the_same_part_of_its_column_as_on_the_page() {
        let half = Block::Chart {
            chart: crate::doc::Chart {
                plot: crate::doc::Plot::Cartesian {
                    categories: vec!["a".into(), "b".into()],
                    series: vec![crate::doc::Series {
                        mark: crate::doc::Mark::Bar,
                        label: "v".into(),
                        color: None,
                        values: vec![Some(1.0), Some(2.0)],
                    }],
                    xlabel: None,
                    ylabel: None,
                },
                width: Some(Length::Percent(50.0)),
                height: None,
            },
            caption: Vec::new(),
        };
        // How wide its grid's first line is: "… RG w x1 y1 m x2 y2 l S".
        let grid = |blocks: &[Block]| {
            let content = laid_out(blocks, 0, 40.0).pages.remove(0).content;
            let line = content.lines().find(|l| l.starts_with("0.85 0.85 0.85 RG")).expect("a grid line").to_owned();
            let n: Vec<f32> = line.split(' ').filter_map(|t| t.parse().ok()).collect();
            n[6] - n[4]
        };
        let on_page = grid(std::slice::from_ref(&half));
        let in_callout = grid(&[tinted("Note", vec![half])]);
        // A tinted callout's column is padded on both sides.
        let page_column = A4.0 - 2.0 * MARGIN_X;
        let column = page_column - 2.0 * CALLOUT_PAD;
        assert!((in_callout / on_page - column / page_column).abs() < 1e-3, "{in_callout} of {on_page}");
    }

    const TINT: [u8; 3] = [238, 243, 253];

    /// A callout on `TINT` headed `heading`, a line for each of its lines.
    fn tinted(heading: &str, blocks: Vec<Block>) -> Block {
        let mut lines = heading.lines().map(|l| Inline::Text(l.into()));
        let mut heading: Vec<Inline> = lines.next().into_iter().collect();
        lines.for_each(|l| heading.extend([Inline::Break, l]));
        Block::Callout { heading, blocks, bar: [37, 99, 235], background: Some(TINT) }
    }

    /// How tall the background is on a page of `l`.
    fn tint_height(l: &Layout, page: usize) -> f32 {
        let fill = format!("{} rg ", rgb(TINT));
        // "r g b rg x y w h re f": the height is the eighth.
        let heights = l.pages[page].content.lines().filter(|l| l.starts_with(&fill));
        heights.map(|l| l.split(' ').nth(7).unwrap().parse::<f32>().unwrap()).sum()
    }

    #[test]
    fn a_callout_without_content_has_room_below_its_heading() {
        let height = tint_height(&laid_out(&[tinted("Note", vec![])], 0, 40.0), 0);
        assert!((height - (GAP + BODY * LEADING + GAP)).abs() < 0.01, "as much room below as above: {height}");
    }

    #[test]
    fn a_callout_in_a_tight_list_has_room_below_its_content() {
        let callout = tinted("Note", vec![Block::Paragraph(vec![Inline::Text("Text.".into())])]);
        let list = Block::List { tight: true, items: vec![("•".into(), vec![callout])] };
        let height = tint_height(&laid_out(&[list], 0, 40.0), 0);
        assert!((height - (GAP + 2.0 * BODY * LEADING + GAP)).abs() < 0.01, "as much room below as above: {height}");
    }

    #[test]
    fn the_room_above_a_callouts_heading_stays_with_it() {
        // Room for the room above and a line, where the heading takes two.
        let l = laid_out(&[tinted("Two\nlines", vec![])], 0, 2.5);
        assert_eq!(tint_height(&l, 0), 0.0, "nothing left on the page before");
        assert!((tint_height(&l, 1) - (GAP + 2.0 * BODY * LEADING + GAP)).abs() < 0.01);
    }

    #[test]
    fn a_word_is_its_parts_without_spaces() {
        let mut w = Words::new(&Fonts::default());
        w.text("plain", &Style::new(Font::Regular, 10.0));
        w.text("bold and", &Style::new(Font::Bold, 10.0));
        w.newline();
        w.text("next", &Style::new(Font::Regular, 10.0));
        let parts: Vec<usize> = w.out.iter().map(|w| w.parts.len()).collect();
        assert_eq!(parts, [2, 1, 1]);
        assert!(w.out[2].newline);
        assert_eq!(wrap(&w.out, 1000.0).len(), 2);
    }
}
