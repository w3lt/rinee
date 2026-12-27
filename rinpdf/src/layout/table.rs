//! Tables: their columns, and their rows on the page.

use std::ops::Range;

use super::{
    Font, Fonts, GAP, Layout, MARGIN_Y, Run, Shown, Style, Word, Words, inlines, line_height, line_width, wrap,
};
use crate::Problem;
use crate::doc::{Align, Inline, Table};

/// The space at each side of a cell's text.
const PAD: f32 = 4.0;
/// A word breaks only in a column narrower than this many times the text's
/// size.
const LEAST: f32 = 6.0;
/// What rounding may add to a width.
const SLACK: f32 = 0.01;

/// How wide what a column holds is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Need {
    /// With its long words broken.
    floor: f32,
    /// With each word whole.
    words: f32,
    /// With each line whole.
    lines: f32,
}

impl Need {
    fn of(cell: &[Word], size: f32) -> Need {
        let mut need = Need::default();
        let mut line = 0.0;
        for (i, word) in cell.iter().enumerate() {
            // Added up as `wrap` does.
            line = if i == 0 || word.newline { word.width } else { line + word.space + word.width };
            need.lines = need.lines.max(line + SLACK);
            need.words = need.words.max(word.width + SLACK);
            let whole = word.parts.iter().flat_map(atoms).map(|a| a.width).fold(LEAST * size, f32::max);
            need.floor = need.floor.max(word.width.min(whole) + SLACK);
        }
        need
    }

    fn max(self, other: Need) -> Need {
        Need {
            floor: self.floor.max(other.floor),
            words: self.words.max(other.words),
            lines: self.lines.max(other.lines),
        }
    }
}

/// The width of each column, `width` in all: what its lines need and a
/// share of the rest; or, if that is too much, between that and what its
/// words need; or else between that and its floor. An error, what the
/// floors need, if even those don't fit.
fn widths(needs: &[Need], width: f32) -> Result<Vec<f32>, f32> {
    let sum = |of: fn(&Need) -> f32| needs.iter().map(of).sum::<f32>();
    let (floor, words, lines) = (sum(|n| n.floor), sum(|n| n.words), sum(|n| n.lines));
    if lines <= width {
        let more = (width - lines) / needs.len() as f32;
        return Ok(needs.iter().map(|n| n.lines + more).collect());
    }
    let between = |low: fn(&Need) -> f32, high: fn(&Need) -> f32, part: f32| {
        needs.iter().map(|n| low(n) + (high(n) - low(n)) * part).collect()
    };
    if words <= width {
        Ok(between(|n| n.words, |n| n.lines, (width - words) / (lines - words)))
    } else if floor <= width {
        Ok(between(|n| n.floor, |n| n.words, (width - floor) / (words - floor)))
    } else {
        Err(floor)
    }
}

/// What never breaks: what a reader sees as one character, as the font's
/// shaping has it, or a formula (`text` is empty).
struct Atom<'a> {
    text: &'a str,
    width: f32,
}

/// The atoms of `run`, in order.
fn atoms(run: &Run) -> Vec<Atom<'_>> {
    let Shown::Glyphs(shaped) = &run.shown else { return vec![Atom { text: "", width: run.width() }] };
    let mut out: Vec<Atom> = Vec::new();
    for glyph in &shaped.glyphs {
        let width = glyph.advance * run.style.size / 1000.0;
        match out.last_mut() {
            Some(last) if glyph.text.is_empty() => last.width += width,
            _ => out.push(Atom { text: &glyph.text, width }),
        }
    }
    out
}

/// `words`, those wider than `width` broken into words no wider, but for
/// one atom that is.
fn broken(fonts: &Fonts, words: Vec<Word>, width: f32) -> Vec<Word> {
    let mut out = Vec::with_capacity(words.len());
    for word in words {
        if word.width <= width {
            out.push(word);
            continue;
        }
        let mut piece = Word { parts: Vec::new(), width: 0.0, ..word };
        for run in word.parts {
            let atoms = atoms(&run);
            let mut from = 0;
            while from < atoms.len() {
                let mut used = piece.width;
                let fit = atoms[from..].iter().take_while(|a| {
                    used += a.width;
                    used <= width
                });
                let mut count = fit.count();
                // Shaped by itself, a part may be wider than it was.
                let part = loop {
                    let n = if piece.parts.is_empty() { count.max(1) } else { count };
                    let Some(part) = (n > 0).then(|| part(fonts, &run, &atoms[from..from + n])) else { break None };
                    if piece.width + part.width() <= width || n == 1 && piece.parts.is_empty() {
                        from += n;
                        break Some(part);
                    }
                    count = n - 1;
                };
                if let Some(part) = part {
                    piece.width += part.width();
                    piece.parts.push(part);
                }
                if from < atoms.len() {
                    let next = Word { parts: Vec::new(), width: 0.0, space: 0.0, newline: false };
                    out.push(std::mem::replace(&mut piece, next));
                }
            }
        }
        out.push(piece);
    }
    out
}

/// The run of `atoms`, some of `run`'s.
fn part(fonts: &Fonts, run: &Run, atoms: &[Atom]) -> Run {
    let Shown::Glyphs(whole) = &run.shown else { return run.clone() };
    let text: String = atoms.iter().map(|a| a.text).collect();
    let shown = if text == run.text { whole.clone() } else { fonts.shape(run.style.font, &text) };
    Run { text, shown: Shown::Glyphs(shown), style: run.style.clone() }
}

/// A line of a cell, measured.
struct Line {
    words: Vec<Word>,
    height: f32,
    /// How far its baseline is above its foot.
    below: f32,
}

/// A cell's lines, which flow down its rows and on to the next page.
struct Flow {
    rows: Range<usize>,
    /// Its text's left and right edges.
    x: (f32, f32),
    align: Align,
    /// One at least, empty in an empty cell.
    lines: Vec<Line>,
}

/// A table's cells, measured.
struct Grid {
    /// In order of their first row.
    flows: Vec<Flow>,
    /// The flows starting in each row.
    starts: Vec<Range<usize>>,
}

/// How far a table's rows are set.
#[derive(Clone)]
struct Progress {
    row: usize,
    /// Whether the row's cells have begun.
    begun: bool,
    /// The flows begun whose rows aren't all set, and how many lines of each
    /// are.
    active: Vec<(usize, usize)>,
}

impl Progress {
    fn at(row: usize) -> Progress {
        Progress { row, begun: false, active: Vec::new() }
    }
}

/// What a page holds of a table's rows. Depths are from its top.
#[derive(Default)]
struct Share {
    /// Each line's flow, its place in it, and how deep its top is.
    lines: Vec<(usize, usize, f32)>,
    depth: f32,
}

/// Whether `height` fits in `room`, but for rounding.
fn fits(height: f32, room: f32) -> bool {
    height <= room + SLACK
}

impl Grid {
    /// The room the first lines of `row`'s cells need.
    fn first_lines(&self, row: usize) -> f32 {
        let flows = self.starts.get(row).map_or(&[][..], |starts| &self.flows[starts.clone()]);
        flows.iter().map(|f| f.lines[0].height + PAD).fold(0.0, f32::max)
    }

    /// Takes from `at` on what fits in `room` of the rows before `end`. A
    /// row begins if a line of each of its cells fits, and ends once each
    /// cell ending in it has no lines left.
    fn fill(&self, at: &mut Progress, end: usize, room: f32) -> Share {
        let mut share = Share::default();
        // How deep each active flow is, and the row's top.
        let mut depths = vec![0.0; at.active.len()];
        let mut top = 0.0;
        while at.row < end {
            if !at.begun {
                if !fits(top + self.first_lines(at.row), room) {
                    break;
                }
                let starting = self.starts[at.row].clone();
                depths.extend(starting.clone().map(|_| top));
                at.active.extend(starting.map(|flow| (flow, 0)));
                at.begun = true;
            }
            let (mut done, mut bottom) = (true, top);
            for ((flow, next), depth) in at.active.iter_mut().zip(&mut depths) {
                let lines = &self.flows[*flow].lines;
                while let Some(line) = lines.get(*next)
                    && fits(*depth + line.height + PAD, room)
                {
                    share.lines.push((*flow, *next, *depth));
                    *depth += line.height;
                    *next += 1;
                }
                if self.flows[*flow].rows.end == at.row + 1 {
                    done &= *next == lines.len();
                    bottom = bottom.max(*depth);
                }
            }
            if !done {
                break;
            }
            let ends = |flow: usize| self.flows[flow].rows.end == at.row + 1;
            let mut flows = at.active.iter();
            depths.retain(|_| flows.next().is_some_and(|(flow, _)| !ends(*flow)));
            at.active.retain(|(flow, _)| !ends(*flow));
            (at.row, at.begun, top) = (at.row + 1, false, bottom + PAD);
        }
        share.depth = depths.iter().filter(|d| **d > 0.0).map(|d| d + PAD).fold(top, f32::max);
        share
    }

    /// The `rows` as they are with all the room they need.
    fn whole(&self, rows: Range<usize>) -> Share {
        self.fill(&mut Progress::at(rows.start), rows.end, f32::INFINITY)
    }
}

impl Layout {
    pub(super) fn table(&mut self, table: &Table) {
        let Some(grid) = self.measure(table) else { return };
        self.gap(GAP);
        // The header stays with the start of a row, whole if it can, on a
        // fresh page if they fit there and not here.
        let header = PAD + grid.whole(0..1).depth;
        let rows = grid.starts.len();
        let row = if rows > 1 { grid.whole(1..2).depth } else { 0.0 };
        let starts = [header + row, header + grid.first_lines(1), header, PAD + grid.first_lines(0)];
        let start = starts.into_iter().find(|h| fits(*h, self.page_room()));
        if start.is_some_and(|h| !fits(h, self.room())) {
            self.new_page();
        }
        let top = self.take(PAD);
        self.rule(self.left, self.right, top, 0.8);
        for row in 0..rows {
            self.row(&grid, row);
            if row == 0 {
                self.rule(self.left, self.right, self.y + PAD / 2.0, 0.5);
            }
        }
        self.rule(self.left, self.right, self.y, 0.8);
        if let Some(caption) = &table.caption {
            self.gap(GAP / 2.0);
            self.paragraph(caption, &Style::new(Font::Regular, self.body), Align::Center);
        }
        self.gap(GAP);
    }

    /// `table`'s cells measured in the column, or `None`, noting why, if
    /// no page can hold them.
    fn measure(&mut self, table: &Table) -> Option<Grid> {
        let columns = table.aligns.len().max(1);
        let rows: Vec<Vec<Vec<Word>>> = std::iter::once(&table.header)
            .chain(&table.rows)
            .enumerate()
            .map(|(r, row)| {
                let style = Style::new(if r == 0 { Font::Bold } else { Font::Regular }, self.body);
                let words = |cell: &Vec<Inline>| {
                    let mut words = Words::new(&self.fonts);
                    inlines(cell, &style, &mut words);
                    words.out
                };
                row.iter().map(words).collect()
            })
            .collect();
        let mut needs = vec![Need::default(); columns];
        for row in &rows {
            for (need, cell) in needs.iter_mut().zip(row) {
                *need = need.max(Need::of(cell, self.body));
            }
        }
        let (width, pads) = (self.right - self.left, 2.0 * PAD * columns as f32);
        let widths = match widths(&needs, width - pads) {
            Ok(widths) => widths,
            Err(need) => {
                self.problems.push(Problem::TooWide { table: table.id, need: need + pads, room: width });
                return None;
            }
        };
        let mut grid = Grid { flows: Vec::new(), starts: Vec::new() };
        // A line is set with the space under it, and the first under the
        // table's rule.
        let most = self.page_room() - 2.0 * PAD;
        for (r, row) in rows.into_iter().enumerate() {
            let first = grid.flows.len();
            let mut left = self.left + PAD;
            for (c, cell) in row.into_iter().enumerate().take(columns) {
                let lines = lines(broken(&self.fonts, cell, widths[c]), widths[c], self.body);
                let tallest = lines.iter().map(|l| l.height).fold(0.0, f32::max);
                if !fits(tallest, most) {
                    self.problems.push(Problem::TooTall {
                        table: table.id,
                        row: r,
                        column: c,
                        need: tallest,
                        room: self.page_room(),
                    });
                    return None;
                }
                let align = table.aligns.get(c).copied().unwrap_or_default();
                grid.flows.push(Flow { rows: r..r + 1, x: (left, left + widths[c]), align, lines });
                left += widths[c] + 2.0 * PAD;
            }
            grid.starts.push(first..grid.flows.len());
        }
        Some(grid)
    }

    /// Sets a row where it is, if it fits there, or on a fresh page, if it
    /// fits that; or else over as many pages as it takes.
    fn row(&mut self, grid: &Grid, row: usize) {
        let whole = grid.whole(row..row + 1).depth;
        let moves = fits(whole, self.page_room()) || !fits(grid.first_lines(row), self.room());
        if !fits(whole, self.room()) && moves {
            self.new_page();
        }
        let mut at = Progress::at(row);
        loop {
            let share = grid.fill(&mut at, row + 1, self.room());
            self.draw_share(grid, &share);
            if at.row > row {
                break;
            }
            self.new_page();
        }
    }

    /// Draws `share` from here down. Its room is taken at once, before its
    /// text is drawn: what is behind the lines, a callout's color, is drawn
    /// as room is taken.
    fn draw_share(&mut self, grid: &Grid, share: &Share) {
        let top = self.take(share.depth);
        for &(flow, line, depth) in &share.lines {
            let Flow { x: (left, right), align, lines, .. } = &grid.flows[flow];
            let Line { words, height, below } = &lines[line];
            let width = line_width(words);
            let x = match align {
                Align::Left => *left,
                Align::Center => (left + right - width) / 2.0,
                Align::Right => right - width,
            };
            self.draw_words(words, x, top - depth - height + below);
        }
    }

    /// The room left on the page, above its footnotes.
    fn room(&self) -> f32 {
        self.y - self.bottom
    }

    /// The room of a page without footnotes.
    fn page_room(&self) -> f32 {
        self.top() - MARGIN_Y
    }
}

/// `words` on lines no wider than `width`, one at least.
fn lines(mut words: Vec<Word>, width: f32, size: f32) -> Vec<Line> {
    let mut counts: Vec<usize> = wrap(&words, width).iter().map(|l| l.len()).collect();
    if counts.is_empty() {
        counts.push(0);
    }
    let line = |count| {
        let words: Vec<Word> = words.drain(..count).collect();
        let (height, below) = line_height(&words, size);
        Line { words, height, below }
    };
    counts.into_iter().map(line).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<Word> {
        let mut words = Words::new(&Fonts::default());
        words.text(text, &Style::new(Font::Regular, 10.0));
        words.out
    }

    fn need(floor: f32, words: f32, lines: f32) -> Need {
        Need { floor, words, lines }
    }

    #[test]
    fn columns_take_what_they_need_as_far_as_there_is_room() {
        let needs = [need(10.0, 20.0, 100.0), need(10.0, 40.0, 60.0)];
        assert_eq!(widths(&needs, 200.0), Ok(vec![120.0, 80.0]), "the rest is shared");
        assert_eq!(widths(&needs, 160.0), Ok(vec![100.0, 60.0]));
        assert_eq!(widths(&needs, 110.0), Ok(vec![60.0, 50.0]), "half way to the words");
        assert_eq!(widths(&needs, 60.0), Ok(vec![20.0, 40.0]));
        assert_eq!(widths(&needs, 40.0), Ok(vec![15.0, 25.0]), "half way to the floors");
        assert_eq!(widths(&needs, 20.0), Ok(vec![10.0, 10.0]));
        assert_eq!(widths(&needs, 19.0), Err(20.0));
    }

    #[test]
    fn a_long_word_needs_six_ems_and_a_short_one_itself() {
        let n = Need::of(&words("a cat"), 10.0);
        assert!(n.floor == n.words && n.words < n.lines, "{n:?}");
        let n = Need::of(&words(&"m".repeat(30)), 10.0);
        assert!((n.floor - 60.0).abs() < 0.1 && n.words > 200.0, "{n:?}");
        assert_eq!(Need::of(&[], 10.0), Need::default());
    }

    #[test]
    fn a_word_breaks_into_words_that_fit() {
        let fonts = Fonts::default();
        // Ligatures, accents apart and Chinese, whose font is another.
        for text in ["officefflinwafer".repeat(5), "e\u{301}".repeat(30), "ab汉字".repeat(20), "x".repeat(200)] {
            let whole: Vec<Word> = words(&text);
            let pieces = broken(&fonts, whole, 50.0);
            assert!(pieces.iter().all(|p| p.width <= 50.0 && !p.parts.is_empty()), "{text}");
            let said: String = pieces.iter().flat_map(|p| &p.parts).map(|r| r.text.as_str()).collect();
            assert_eq!(said, text);
            assert!(pieces.iter().all(|p| !p.parts[0].text.starts_with('\u{301}')));
        }
        // Too narrow for any: one at a time, never none.
        assert_eq!(broken(&fonts, words("mmm"), 1.0).len(), 3);
    }
}
