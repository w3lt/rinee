//! Tables: their columns, and their rows on the page.

use std::ops::Range;

use super::{
    FOOT_GAP, Font, Fonts, GAP, LEADING, Layout, Run, SLACK, Shown, Style, Word, Words, fits, inlines, line_height,
    line_width, wrap,
};
use crate::Problem;
use crate::doc::{Align, Block, Cell, Table};

/// The space at each side of a cell's text.
const PAD: f32 = 4.0;
/// A word breaks only in a column narrower than this many times the text's
/// size.
const LEAST: f32 = 6.0;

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

/// Gives `columns` what one cell over all of them needs, spreading evenly
/// what they lack of it.
fn spread(columns: &mut [Need], cell: Need) {
    let count = columns.len() as f32;
    let mut raise = |of: fn(&mut Need) -> &mut f32, need: f32| {
        let has: f32 = columns.iter_mut().map(|n| *of(n)).sum();
        let more = (need - has).max(0.0) / count;
        columns.iter_mut().for_each(|n| *of(n) += more);
    };
    raise(|n| &mut n.floor, cell.floor);
    raise(|n| &mut n.words, cell.words);
    raise(|n| &mut n.lines, cell.lines);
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
                let least = usize::from(piece.parts.is_empty());
                if let Some((count, part)) = fitting(fonts, &run, &atoms[from..], width - piece.width, least) {
                    from += count;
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

/// The run of as many of `atoms`, the next of `run`'s, as fit in `room`, and
/// how many they are: `least` of them whether they fit or not. `None` if
/// that is none.
fn fitting(fonts: &Fonts, run: &Run, atoms: &[Atom], room: f32, least: usize) -> Option<(usize, Run)> {
    let mut used = 0.0;
    let fit = atoms.iter().take_while(|a| {
        used += a.width;
        used <= room
    });
    // Shaped by itself, a part may be wider than it was.
    let counts = (least.max(1)..=fit.count().max(least)).rev();
    counts.map(|n| (n, part(fonts, run, &atoms[..n]))).find(|(n, part)| *n == least || part.width() <= room)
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
    /// Whether it is over several columns.
    wide: bool,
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
    /// How many rows are the header, how high it is with the rule above it,
    /// and whether it repeats.
    headers: usize,
    head: f32,
    repeats: bool,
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
    /// How deep the foot is of each row that ends on it.
    ends: Vec<(usize, f32)>,
    depth: f32,
}

impl Grid {
    /// The room the first lines of `row`'s cells need.
    fn first_lines(&self, row: usize) -> f32 {
        let flows = self.starts.get(row).map_or(&[][..], |starts| &self.flows[starts.clone()]);
        flows.iter().map(|f| f.lines[0].height + PAD).fold(0.0, f32::max)
    }

    /// The heights the table may start with, the best first: its header with
    /// the first rows, whole if they can be; with the first alone; with the
    /// start of it; the header alone; and the start of that.
    fn starts_of_it(&self) -> [f32; 5] {
        let row = self.headers;
        let rows = if row < self.starts.len() { self.whole(self.tied(row)).depth } else { 0.0 };
        let (own, first) = (self.own(row), self.first_lines(row));
        [self.head + rows, self.head + own.max(first), self.head + first, self.head, PAD + self.first_lines(0)]
    }

    /// How high `row` is by the cells it alone has.
    fn own(&self, row: usize) -> f32 {
        let flows = self.starts.get(row).map_or(&[][..], |starts| &self.flows[starts.clone()]);
        flows
            .iter()
            .filter(|f| f.rows.len() == 1)
            .map(|f| f.lines.iter().map(|l| l.height).sum::<f32>() + PAD)
            .fold(0.0, f32::max)
    }

    /// Takes from `at` on what fits in `room` of the rows before `end`, the
    /// next page having `fresh` for them. A row begins if a line of each of
    /// its cells fits, unless it would be whole there and not here, but for
    /// one right under the header; it ends once each cell ending in it has
    /// no lines left.
    fn fill(&self, at: &mut Progress, end: usize, room: f32, fresh: f32) -> Share {
        let mut share = Share::default();
        // How deep each active flow is, and the row's top.
        let mut depths = vec![0.0; at.active.len()];
        let mut top = 0.0;
        while at.row < end {
            if !at.begun {
                if !fits(top + self.first_lines(at.row), room) {
                    break;
                }
                let own = self.own(at.row);
                let moves = top > 0.0 || at.row > self.headers && !fits(fresh, room);
                if moves && !fits(top + own, room) && fits(own, fresh) {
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
            top = bottom + PAD;
            share.ends.push((at.row, top));
            (at.row, at.begun) = (at.row + 1, false);
        }
        share.depth = depths.iter().filter(|d| **d > 0.0).map(|d| d + PAD).fold(top, f32::max);
        share
    }

    /// The room the lines due at `at` need: the next of each cell begun, and
    /// the first of the row's to begin.
    fn due(&self, at: &Progress) -> f32 {
        let next = at.active.iter().filter_map(|&(flow, next)| self.flows[flow].lines.get(next));
        let first = if at.begun { 0.0 } else { self.first_lines(at.row) };
        next.map(|l| l.height + PAD).fold(first, f32::max)
    }

    /// The rows from `start` on that merged cells tie together.
    fn tied(&self, start: usize) -> Range<usize> {
        let (mut row, mut end) = (start, start + 1);
        while row < end {
            end = self.flows[self.starts[row].clone()].iter().map(|f| f.rows.end).fold(end, usize::max);
            row += 1;
        }
        start..end
    }

    /// The `rows` as they are with all the room they need.
    fn whole(&self, rows: Range<usize>) -> Share {
        self.fill(&mut Progress::at(rows.start), rows.end, f32::INFINITY, 0.0)
    }
}

impl Layout {
    /// Sets `table` under `headings`, on the page it starts on if one can
    /// hold them together.
    pub(super) fn headed_table(&mut self, headings: &[Block], table: &Table) {
        let Some(grid) = self.measure(table) else { return self.blocks(headings) };
        let (height, words) = self.headings_height(headings);
        let mut placed = false;
        if let Some(above) = headings.iter().find_map(|b| self.space_over(b))
            && let Some(start) = self.start(table, &grid, height + GAP, words)
        {
            placed = true;
            // Each heading asks for three lines after it.
            let start = start.max(3.0 * self.body * LEADING);
            while self.started() && !fits(above + height + GAP + start, self.room()) {
                self.new_page();
            }
        }
        headings.iter().for_each(|b| self.block(b));
        self.table(table, &grid, placed);
    }

    /// The room `table`, measured as `grid`, takes here to start under what
    /// is `over` it, the headings of `words`: its caption, the footnotes of
    /// both, and the most of `grid`'s starts that a page can hold with all
    /// of these. `None` if no page can.
    fn start(&mut self, table: &Table, grid: &Grid, over: f32, mut words: Vec<Word>) -> Option<f32> {
        let mut starts = grid.starts_of_it().to_vec();
        if over > 0.0 || !table.caption.is_empty() {
            // Better apart from these than its header from its rows.
            starts.truncate(3);
        }
        let mut height = 0.0;
        if !table.caption.is_empty() {
            let caption = self.caption_words(table);
            let lines = wrap(&caption, self.right - self.left);
            height = lines.iter().map(|l| line_height(l, self.body).0).sum::<f32>() + GAP / 2.0;
            words.extend(caption);
        }
        // Together: they may refer to the same.
        let notes = self.new_notes(&words);
        let (notes, ..) = self.notes_room(&notes, over + height, self.page_room());
        // On a page of their own, the footnotes have the space above them.
        let fresh = over + height + if notes > 0.0 { notes + FOOT_GAP } else { 0.0 };
        let here = height + self.foot_room(notes);
        starts.into_iter().find(|start| fits(fresh + start, self.page_room())).map(|start| here + start)
    }

    fn caption_words(&self, table: &Table) -> Vec<Word> {
        let mut words = Words::new(&self.fonts);
        inlines(&table.caption, &Style::new(Font::Regular, self.body), &mut words);
        words.out
    }

    /// Sets `table`, measured as `grid`: here if it was `placed` with its
    /// headings, or else on a fresh page if it can start there and not here.
    /// A caption no page holds with the start is set as text is.
    fn table(&mut self, table: &Table, grid: &Grid, placed: bool) {
        self.gap(GAP);
        let start = if placed { Some(0.0) } else { self.start(table, grid, 0.0, Vec::new()) };
        let apart = start.is_none() && !table.caption.is_empty();
        while self.started() && start.is_some_and(|start| !fits(start, self.room())) {
            self.new_page();
        }
        if !table.caption.is_empty() {
            let words = self.caption_words(table);
            let under = std::mem::replace(&mut self.under, GAP / 2.0 + 3.0 * self.body * LEADING);
            self.lines(&words, self.body, Align::Center);
            self.under = under;
            self.gap(GAP / 2.0);
        }
        if apart {
            let start = grid.starts_of_it().into_iter().find(|start| fits(*start, self.page_room()));
            while self.started() && start.is_some_and(|start| !fits(start, self.room())) {
                self.new_page();
            }
        }
        self.header(grid);
        let mut row = grid.headers;
        while row < grid.starts.len() {
            let tied = grid.tied(row);
            row = tied.end;
            self.tied_rows(grid, tied);
        }
        self.rule(self.left, self.right, self.y, 0.8);
        self.gap(GAP);
    }

    /// `table`'s cells measured in the column, or `None`, noting why, if
    /// no page can hold them.
    fn measure(&mut self, table: &Table) -> Option<Grid> {
        let columns = table.aligns.len();
        // Each cell's row, column, columns, rows and words.
        let mut cells = Vec::new();
        for (r, row) in table.rows.iter().enumerate() {
            let style = Style::new(if r < table.headers { Font::Bold } else { Font::Regular }, self.body);
            for (c, cell) in row.iter().enumerate() {
                if let Cell::Own { content, columns, rows } = cell {
                    let mut words = Words::new(&self.fonts);
                    inlines(content, &style, &mut words);
                    cells.push((r, c, *columns, *rows, words.out));
                }
            }
        }
        let mut needs = vec![Need::default(); columns];
        let mut wide = Vec::new();
        for (_, c, across, _, words) in &cells {
            let need = Need::of(words, self.body);
            if *across == 1 {
                needs[*c] = needs[*c].max(need);
            } else {
                // The space between the columns is its own.
                let own = 2.0 * PAD * (across - 1) as f32;
                let less = |n: f32| (n - own).max(0.0);
                let need = Need { floor: less(need.floor), words: less(need.words), lines: less(need.lines) };
                wide.push((*c, *across, need));
            }
        }
        // The narrow ones first: what they give counts for the wider.
        wide.sort_by_key(|(_, across, _)| *across);
        for (c, across, need) in wide {
            spread(&mut needs[c..c + across], need);
        }
        let (width, pads) = (self.right - self.left, 2.0 * PAD * columns as f32);
        let widths = match widths(&needs, width - pads) {
            Ok(widths) => widths,
            Err(need) => {
                self.problems.push(Problem::TooWide { table: table.id, need: need + pads, room: width });
                return None;
            }
        };
        // Where each column's text starts.
        let mut lefts = vec![self.left + PAD];
        widths.iter().for_each(|w| lefts.push(lefts[lefts.len() - 1] + w + 2.0 * PAD));
        let mut grid =
            Grid { flows: Vec::new(), starts: Vec::new(), headers: table.headers, head: 0.0, repeats: false };
        let mut cells = cells.into_iter().peekable();
        for r in 0..table.rows.len() {
            let start = grid.flows.len();
            while let Some((_, c, across, down, words)) = cells.next_if(|cell| cell.0 == r) {
                let x = (lefts[c], lefts[c + across] - 2.0 * PAD);
                let width = x.1 - x.0;
                let lines = lines(broken(&self.fonts, words, width), width, self.body);
                // It is set with the space under it, and at first the rule
                // above.
                let need = lines.iter().map(|l| l.height).fold(0.0, f32::max) + 2.0 * PAD;
                if !fits(need, self.page_room()) {
                    let room = self.page_room();
                    self.problems.push(Problem::TooTall { table: table.id, row: r, column: c, need, room });
                    return None;
                }
                grid.flows.push(Flow { rows: r..r + down, wide: across > 1, x, align: table.aligns[c], lines });
            }
            // A row none of whose cells ends in it is still a line high.
            if !grid.flows[start..].iter().any(|f| f.rows.len() == 1) {
                let lines = lines(Vec::new(), 0.0, self.body);
                grid.flows.push(Flow { rows: r..r + 1, wide: false, x: (0.0, 0.0), align: Align::Left, lines });
            }
            grid.starts.push(start..grid.flows.len());
        }
        grid.head = PAD + grid.whole(0..grid.headers).depth;
        grid.repeats = grid.headers > 0 && grid.head <= self.page_room() / 2.0;
        Some(grid)
    }

    /// Sets the rule above the table and its header, over as many pages as
    /// it takes.
    fn header(&mut self, grid: &Grid) {
        let top = self.take(PAD);
        self.rule(self.left, self.right, top, 0.8);
        let mut at = Progress::at(0);
        while at.row < grid.headers {
            let share = grid.fill(&mut at, grid.headers, self.room(), self.page_room());
            self.draw_share(grid, &share);
            if at.row < grid.headers {
                self.new_page();
            }
        }
        if grid.headers > 0 {
            self.rule(self.left, self.right, self.y + PAD / 2.0, 0.5);
        }
    }

    /// Sets the `rows` a merged cell ties, or one alone, where they are if
    /// they fit there, or on a fresh page if they fit that; or else over as
    /// many pages as they take, from here on.
    fn tied_rows(&mut self, grid: &Grid, rows: Range<usize>) {
        let whole = grid.whole(rows.clone()).depth;
        let fresh = self.page_room() - if grid.repeats { grid.head } else { 0.0 };
        // The first stay under the header.
        let moves = fits(whole, fresh) && rows.start > grid.headers;
        let mut at = Progress::at(rows.start);
        if !fits(whole, self.room()) && (moves || !fits(grid.first_lines(rows.start), self.room())) {
            self.next_page(grid, &at, fresh, if at.row == rows.start { whole } else { 0.0 });
        }
        loop {
            let share = grid.fill(&mut at, rows.end, self.room(), fresh);
            self.draw_share(grid, &share);
            if at.row >= rows.end {
                break;
            }
            self.next_page(grid, &at, fresh, if at.row == rows.start { whole } else { 0.0 });
        }
    }

    /// Goes on from `at` on a new page, which has `fresh` for the rows under
    /// the header; it is there again unless what is due wouldn't fit. Goes past
    /// pages on which footnotes that go on leave no room for that, or for rows
    /// to begin that would be whole on another: all, `whole` high, or the next.
    fn next_page(&mut self, grid: &Grid, at: &Progress, fresh: f32, whole: f32) {
        self.new_page();
        let due = grid.due(at);
        let repeats = grid.repeats && fits(grid.head + due, self.page_room());
        let begin = if at.begun { [0.0; 2] } else { [whole, grid.own(at.row)] };
        let need = begin.into_iter().filter(|rows| fits(*rows, fresh)).fold(due, f32::max);
        let need = need + if repeats { grid.head } else { 0.0 };
        while self.started() && !fits(need, self.room()) {
            self.new_page();
        }
        if repeats {
            self.header(grid);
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
        // A thin rule under each heading over several columns of others.
        for &(row, depth) in share.ends.iter().filter(|(row, _)| row + 1 < grid.headers) {
            for flow in
                grid.flows.iter().take_while(|f| f.rows.start <= row).filter(|f| f.wide && f.rows.end == row + 1)
            {
                self.rule(flow.x.0, flow.x.1, top - depth + PAD / 2.0, 0.3);
            }
        }
    }

    /// The room left on the page, above its footnotes.
    fn room(&self) -> f32 {
        self.y - self.bottom
    }
}

/// `words` on lines no wider than `width`, one at least.
fn lines(words: Vec<Word>, width: f32, size: f32) -> Vec<Line> {
    let mut counts: Vec<usize> = wrap(&words, width).iter().map(|l| l.len()).collect();
    if counts.is_empty() {
        counts.push(0);
    }
    let mut words = words.into_iter();
    let line = |count| {
        let words: Vec<Word> = words.by_ref().take(count).collect();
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
