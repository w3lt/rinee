//! Tables: their columns, and their rows on the page.

use std::collections::HashSet;
use std::ops::Range;

use super::{
    FOOT_GAP, Font, Fonts, GAP, LEADING, Layout, Run, SLACK, Shown, Style, Word, Words, fits, inlines, line_height,
    line_width, wrap,
};
use crate::Problem;
use crate::doc::{Align, Block, Cell, Inline, Table};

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
    /// The footnotes it refers to.
    notes: Vec<usize>,
    /// How high what must be on a page with them is: they are whole if it can
    /// hold them with that.
    over: f32,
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
    foot: Foot,
}

/// The footnotes some lines bring to their page's foot.
#[derive(Clone, Default)]
struct Foot {
    notes: Vec<usize>,
    /// The room they need there, but for the space above a page's first.
    height: f32,
    /// Whether the last go on on the next page.
    open: bool,
    /// Whether some only start there.
    waits: bool,
}

/// What a page has for rows.
struct Space<'a> {
    room: f32,
    /// What the next page will have.
    fresh: f32,
    /// What the page has that their footnotes are whole if they fit.
    page: f32,
    /// What sets the rows' footnotes at the page's foot, if they go there.
    layout: Option<&'a Layout>,
    /// The header's footnotes, which go there with the first row's.
    above: &'a [usize],
}

impl Space<'_> {
    /// The foot with `notes` too, whole if they can be with `over`, if `depth`
    /// of the rows fits over it.
    fn with(&self, foot: &Foot, notes: &[usize], over: f32, depth: f32) -> Option<Foot> {
        let Some(layout) = self.layout else { return fits(depth, self.room).then(Foot::default) };
        let foot = layout.foot_with(foot, notes, over, self.page)?;
        fits(depth + layout.room_for(&foot), self.room).then_some(foot)
    }
}

/// Lines set at once: the flow of each and its place in it, how high what must
/// be on a page with their footnotes is, and those.
type Step = (Vec<(usize, usize)>, f32, Vec<usize>);

/// How a row begins on a page.
enum Start {
    /// It doesn't.
    No,
    /// Each of its cells where it can.
    Apart,
    /// The first line of each side by side: the foot and the depth with them.
    Together(Foot, f32),
}

impl Grid {
    /// The cells starting in `row`.
    fn starting(&self, row: usize) -> &[Flow] {
        self.starts.get(row).map_or(&[], |starts| &self.flows[starts.clone()])
    }

    /// The room the first lines of `row`'s cells need, but for their
    /// footnotes; and those.
    fn first_lines(&self, row: usize) -> (f32, Vec<usize>) {
        let lines = || self.starting(row).iter().map(|f| &f.lines[0]);
        (lines().map(|l| l.height + PAD).fold(0.0, f32::max), notes(lines()))
    }

    /// How high what must be with the footnotes of `row`'s first lines is.
    fn over(&self, row: usize) -> f32 {
        self.starting(row).iter().map(|f| f.lines[0].over).fold(0.0, f32::max)
    }

    /// How high `rows` are together; of one, the cells it alone has and the
    /// first lines of the others.
    fn height(&self, rows: Range<usize>) -> f32 {
        if rows.len() == 1 { self.own(rows.start).0.max(self.first_lines(rows.start).0) } else { self.all(rows).depth }
    }

    /// The same lines of `rows` as they are set if all are on a page: the
    /// highest first, and a row's first ones together.
    fn steps(&self, rows: Range<usize>) -> Vec<Step> {
        let mut lines = self.all(rows.clone()).lines;
        lines.retain(|&(flow, line, _)| line == 0 || rows.len() > 1 || self.flows[flow].rows.len() == 1);
        lines.sort_by(|a, b| a.2.total_cmp(&b.2));
        let steps = lines.chunk_by(|a, b| a.1 == 0 && b.1 == 0 && a.2 == b.2).map(|lines| {
            let places: Vec<(usize, usize)> = lines.iter().map(|&(flow, line, _)| (flow, line)).collect();
            let each = || places.iter().map(|&(flow, line)| &self.flows[flow].lines[line]);
            let (over, notes) = (each().map(|l| l.over).fold(0.0, f32::max), notes(each()));
            (places, over, notes)
        });
        steps.collect()
    }

    /// How high `row` is by the cells it alone has, but for their footnotes;
    /// and those.
    fn own(&self, row: usize) -> (f32, Vec<usize>) {
        let cells = || self.starting(row).iter().filter(|f| f.rows.len() == 1);
        let height = cells().map(|f| f.lines.iter().map(|l| l.height).sum::<f32>() + PAD).fold(0.0, f32::max);
        (height, notes(cells().flat_map(|f| &f.lines)))
    }

    /// How high `rows` are with all the room they need, but for their
    /// footnotes; and those.
    fn whole(&self, rows: Range<usize>) -> (f32, Vec<usize>) {
        (self.all(rows.clone()).depth, self.notes(rows))
    }

    /// The footnotes `rows` refer to.
    fn notes(&self, rows: Range<usize>) -> Vec<usize> {
        notes(rows.flat_map(|row| self.starting(row)).flat_map(|f| &f.lines))
    }

    /// The `rows` on a page with all the room they need, without their
    /// footnotes.
    fn all(&self, rows: Range<usize>) -> Share {
        let space = Space { room: f32::INFINITY, fresh: 0.0, page: 0.0, layout: None, above: &[] };
        self.fill(&mut Progress::at(rows.start), rows.end, &space)
    }

    /// What the table may start with, the best first: its header with the
    /// first rows, whole if they can be; with the first alone; with the start
    /// of it; the header alone; and the start of that. Each is a height and
    /// the footnotes in it.
    fn starts_of_it(&self) -> [(f32, Vec<usize>); 5] {
        let row = self.headers;
        let rows = if row < self.starts.len() { self.whole(self.tied(row)) } else { Default::default() };
        let (own, first) = (self.own(row), self.first_lines(row));
        let own = (own.0.max(first.0), own.1.into_iter().chain(first.1.iter().copied()).collect());
        let header = self.notes(0..self.headers);
        let under = |(height, notes): (f32, Vec<usize>)| (self.head + height, [&header[..], &notes].concat());
        let start = self.first_lines(0);
        [under(rows), under(own), under(first), under(Default::default()), (PAD + start.0, start.1)]
    }

    /// How `row` begins, its top at `top` of what the page has of the rows,
    /// `share`: if a line of each of its cells fits, unless it would be whole
    /// on the next page and not here, but for one right under the header.
    fn begin(&self, row: usize, top: f32, share: &Share, space: &Space) -> Start {
        let (first, notes) = self.first_lines(row);
        let depth = share.depth.max(top + first);
        let start = match space.layout {
            // What the table starts with has no better page than this.
            Some(layout) if row <= self.headers => {
                let above = if row == self.headers { space.above } else { &[] };
                layout.foot_here(&share.foot, &[above, &notes].concat(), depth, self.over(row), space.room)
            }
            _ => space.with(&share.foot, &notes, self.over(row), depth),
        };
        let start = match start {
            Some(foot) => Start::Together(foot, depth),
            // No page can hold them with their footnotes.
            None if fits(depth, space.room)
                && space
                    .layout
                    .is_some_and(|l| !fits(l.alone(&notes, first, self.over(row), space.page), l.page_room())) =>
            {
                Start::Apart
            }
            None => return Start::No,
        };
        let moves = top > 0.0 || row > self.headers && !fits(space.fresh, space.room);
        let Some(layout) = space.layout.filter(|_| moves) else { return start };
        let here = layout
            .together(self, row..row + 1, &share.foot, space.page)
            .is_some_and(|(height, foot)| fits(share.depth.max(top + height) + layout.room_for(&foot), space.room));
        if !here && layout.need(self, row..row + 1, space.fresh).is_some() { Start::No } else { start }
    }

    /// Takes the lines that fit of the cells begun, `depths` deep so far, to
    /// `lines`: each with its cell's place among them.
    fn flow(
        &self,
        at: &mut Progress,
        depths: &mut [f32],
        share: &mut Share,
        lines: &mut Vec<(usize, (usize, usize, f32))>,
        space: &Space,
    ) {
        let mut going: Vec<usize> = (0..depths.len()).collect();
        // The highest line first: its footnotes leave less room for those
        // under it.
        while let Some(k) = (0..going.len()).min_by(|&a, &b| depths[going[a]].total_cmp(&depths[going[b]])) {
            let i = going[k];
            let (flow, next) = at.active[i];
            let line = self.flows[flow].lines.get(next).and_then(|line| {
                let depth = share.depth.max(depths[i] + line.height + PAD);
                let foot = space.with(&share.foot, &line.notes, line.over, depth)?;
                Some((line.height, depth, foot))
            });
            let Some((height, depth, foot)) = line else {
                going.remove(k);
                continue;
            };
            lines.push((i, (flow, next, depths[i])));
            (share.depth, share.foot) = (depth, foot);
            depths[i] += height;
            at.active[i].1 += 1;
        }
    }

    /// Takes from `at` on what fits in `space` of the rows before `end`, each
    /// line with its footnotes. A row ends once each cell ending in it has no
    /// lines left.
    fn fill(&self, at: &mut Progress, end: usize, space: &Space) -> Share {
        let mut share = Share::default();
        // How deep each active flow is, and the row's top.
        let mut depths = vec![0.0; at.active.len()];
        let mut top: f32 = 0.0;
        while at.row < end {
            let mut lines = Vec::new();
            if !at.begun {
                let start = self.begin(at.row, top, &share, space);
                if matches!(start, Start::No) {
                    break;
                }
                let together = matches!(start, Start::Together(..));
                for flow in self.starts[at.row].clone() {
                    if together {
                        lines.push((at.active.len(), (flow, 0, top)));
                    }
                    depths.push(top + if together { self.flows[flow].lines[0].height } else { 0.0 });
                    at.active.push((flow, usize::from(together)));
                }
                if let Start::Together(foot, depth) = start {
                    (share.foot, share.depth) = (foot, depth);
                }
                at.begun = true;
            }
            self.flow(at, &mut depths, &mut share, &mut lines, space);
            // Drawn cell by cell.
            lines.sort_by_key(|(i, _)| *i);
            share.lines.extend(lines.into_iter().map(|(_, line)| line));
            let (mut done, mut bottom) = (true, top);
            for ((flow, next), depth) in at.active.iter().zip(&depths) {
                if self.flows[*flow].rows.end == at.row + 1 {
                    done &= *next == self.flows[*flow].lines.len();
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
            share.depth = share.depth.max(top);
            share.ends.push((at.row, top));
            (at.row, at.begun) = (at.row + 1, false);
        }
        share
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
}

/// The footnotes `lines` refer to, in order.
fn notes<'a>(lines: impl Iterator<Item = &'a Line>) -> Vec<usize> {
    lines.flat_map(|l| &l.notes).copied().collect()
}

impl Layout {
    /// Those of `notes` that are neither on a page nor in `foot`, each once,
    /// in order.
    fn unset(&self, foot: &Foot, notes: &[usize]) -> Vec<usize> {
        let mut new: Vec<usize> =
            notes.iter().copied().filter(|n| !self.placed.contains(n) && !foot.notes.contains(n)).collect();
        new.sort_unstable();
        new.dedup();
        new
    }

    /// `foot` with `notes` too, of lines `height` high: as many of them whole
    /// as a page with room for `page` can hold with these, and the start of the
    /// next. `None` if one before goes on on the next page.
    fn foot_with(&self, foot: &Foot, notes: &[usize], height: f32, page: f32) -> Option<Foot> {
        let new = self.unset(foot, notes);
        if new.is_empty() {
            return Some(foot.clone());
        }
        if foot.open {
            return None;
        }
        let (room, whole, started) = self.notes_room(&new, height, page);
        let open = whole < new.len();
        let mut notes = [&foot.notes[..], &new].concat();
        if !open {
            notes.sort_unstable();
        }
        Some(Foot { notes, height: foot.height + room, open, waits: started < new.len() })
    }

    /// The room `foot` takes on this page.
    fn room_for(&self, foot: &Foot) -> f32 {
        if foot.notes.is_empty() { 0.0 } else { self.foot_room(foot.height) }
    }

    /// `foot` on this page with as many of `notes` whole as `room` can hold
    /// under `height` of the rows, or `over` if that is more, and the start of
    /// the next; if that fits.
    fn foot_here(&self, foot: &Foot, notes: &[usize], height: f32, over: f32, room: f32) -> Option<Foot> {
        // The space above them may be there already.
        let space = if self.foot.is_empty() { 0.0 } else { FOOT_GAP };
        let with = self.foot_with(foot, notes, over.max(height + foot.height), room + space)?;
        fits(height + self.room_for(&with), room).then_some(with)
    }

    /// How high `rows` are together on a page, and `foot` with what their lines
    /// must have there of their footnotes, if the next page has `page`; of one
    /// row, the cells it alone has and the first lines of the others. `None` if
    /// a footnote that goes on leaves the next no room.
    fn together(&self, grid: &Grid, rows: Range<usize>, foot: &Foot, page: f32) -> Option<(f32, Foot)> {
        let (height, mut foot) = (grid.height(rows.clone()), foot.clone());
        if !grid.notes(rows.clone()).is_empty() {
            for (_, over, notes) in grid.steps(rows) {
                foot = self.foot_with(&foot, &notes, over, page)?;
            }
        }
        Some((height, foot))
    }

    /// Finds what must be on a page with each footnote of `rows`: all of these,
    /// if one that has `page` for them can hold them and those `above` with the
    /// start of the last; or else its row, if one can hold that so; or its line.
    fn weigh(&self, grid: &mut Grid, rows: Range<usize>, page: f32, above: &[usize]) {
        if grid.notes(rows.clone()).is_empty() || self.weigh_whole(grid, rows.clone(), page, above) {
            return;
        }
        for row in rows.clone().filter(|_| rows.len() > 1) {
            self.weigh_whole(grid, row..row + 1, page, if row == rows.start { above } else { &[] });
        }
    }

    /// Finds that it is all of `rows`, if a page can hold them so; returns
    /// whether one can.
    fn weigh_whole(&self, grid: &mut Grid, rows: Range<usize>, page: f32, above: &[usize]) -> bool {
        let height = grid.height(rows.clone());
        let Some(mut foot) = self.foot_with(&Foot::default(), above, height, page) else { return false };
        let mut found = Vec::new();
        for (places, _, notes) in grid.steps(rows) {
            let over = height + foot.height;
            match self.foot_with(&foot, &notes, over, page) {
                Some(with) if !with.waits => foot = with,
                _ => return false,
            }
            // Those above are set with the first.
            found.push((places, if found.is_empty() { height } else { over }));
        }
        let space = if foot.notes.is_empty() { 0.0 } else { FOOT_GAP };
        if !fits(height + space + foot.height, page) {
            return false;
        }
        for (places, over) in found {
            places.into_iter().for_each(|(flow, line)| grid.flows[flow].lines[line].over = over);
        }
        true
    }

    /// The room `rows` need to be together on a page of their own, which has
    /// `page` for them. `None` if it can't hold them so.
    fn need(&self, grid: &Grid, rows: Range<usize>, page: f32) -> Option<f32> {
        let (height, foot) = self.together(grid, rows, &Foot::default(), page)?;
        let need = height + if foot.notes.is_empty() { 0.0 } else { FOOT_GAP + foot.height };
        fits(need, page).then_some(need)
    }

    /// The room lines `height` high need with what they must have of `notes`
    /// on a page of their own, where the rows have `page`.
    fn alone(&self, notes: &[usize], height: f32, over: f32, page: f32) -> f32 {
        let new = self.unset(&Foot::default(), notes);
        height + if new.is_empty() { 0.0 } else { FOOT_GAP + self.notes_room(&new, over, page).0 }
    }

    /// The room the lines due at `at` need on a page, where the rows have
    /// `page`: the next of each cell begun, and the first of the row's to
    /// begin.
    fn due(&self, grid: &Grid, at: &Progress, page: f32) -> f32 {
        let next = at.active.iter().filter_map(|&(flow, next)| grid.flows[flow].lines.get(next));
        let first = if at.begun { &[] } else { grid.starting(at.row) }.iter().map(|f| &f.lines[0]);
        let each = next.chain(first).map(|l| self.alone(&l.notes, l.height + PAD, l.over, page)).fold(0.0, f32::max);
        // Those of a row begin together if they can.
        let (height, notes) = if at.begun { Default::default() } else { grid.first_lines(at.row) };
        let together = self.alone(&notes, height, grid.over(at.row), page);
        if fits(together, self.page_room()) { each.max(together) } else { each }
    }

    /// Sets `table` under `headings`, on the page it starts on if one can
    /// hold them together.
    pub(super) fn headed_table(&mut self, headings: &[Block], table: &Table) {
        let (height, words) = self.headings_height(headings);
        let notes = self.new_notes(&words);
        let caption = self.caption_words(&table.caption);
        let above = self.new_notes(&caption);
        let above = above.iter().chain(&notes).chain(&self.held).copied().collect();
        let Some(mut grid) = self.measure(table, above) else { return self.blocks(headings) };
        let mut placed = false;
        if let Some(above) = headings.iter().find_map(|b| self.space_over(b)) {
            while let Some(start) = self.start(&table.caption, &grid, height + GAP, &notes) {
                placed = true;
                // Each heading asks for three lines after it.
                let start = start.max(3.0 * self.body * LEADING);
                if !self.started() || fits(above + height + GAP + start, self.room()) {
                    break;
                }
                self.new_page();
            }
        }
        self.holds = placed;
        headings.iter().for_each(|b| self.block(b));
        self.table(table, &mut grid, placed);
    }

    /// The room the table measured as `grid` takes here to start under what
    /// is `over` it, the headings that refer to `notes`: its `caption`, the
    /// footnotes of both, and the most of `grid`'s starts that a page can hold
    /// with all of these. `None` if no page can.
    fn start(&mut self, caption: &[Inline], grid: &Grid, over: f32, notes: &[usize]) -> Option<f32> {
        // Better apart from these than its header from its rows.
        let count = if over > 0.0 || !caption.is_empty() { 3 } else { 5 };
        let (mut height, mut notes) = (0.0, notes.to_vec());
        if !caption.is_empty() {
            let caption = self.caption_words(caption);
            let lines = wrap(&caption, self.right - self.left);
            height = lines.iter().map(|l| line_height(l, self.body).0).sum::<f32>() + GAP / 2.0;
            notes.extend(self.new_notes(&caption));
        }
        let over = over + height;
        let starts = grid.starts_of_it();
        let foots = starts.iter().take(count).map(|(start, own)| {
            let notes = [&notes[..], own].concat();
            let foot = self.foot_with(&Foot::default(), &notes, over + start, self.page_room())?;
            // On a page of their own, they have the space above them.
            let space = if foot.notes.is_empty() { 0.0 } else { FOOT_GAP };
            fits(over + start + space + foot.height, self.page_room()).then_some(foot)
        });
        let foots: Vec<Option<Foot>> = foots.collect();
        // For rows to be whole only the last of their own footnotes goes on,
        // unless one of the first lines' does.
        let goes_on = foots[2].as_ref().is_none_or(|foot| foot.open);
        notes.extend(grid.notes(0..grid.headers));
        let whole = |foot: &Foot| !foot.open || !foot.waits && foot.notes.last().is_some_and(|n| !notes.contains(n));
        let found = starts.iter().zip(&foots).enumerate().find_map(|(i, ((start, _), foot))| {
            foot.as_ref().filter(|foot| i >= 2 || goes_on || whole(foot)).map(|foot| (start, foot))
        });
        found.map(|(start, foot)| height + start + self.room_for(foot))
    }

    /// Starts a page if the table measured as `grid` can start on a fresh one
    /// under `caption`, and not here; returns the room that takes, or `None` if
    /// no page has it.
    fn start_page(&mut self, caption: &[Inline], grid: &Grid) -> Option<f32> {
        loop {
            let start = self.start(caption, grid, 0.0, &[])?;
            if !self.started() || fits(start, self.room()) {
                return Some(start);
            }
            self.new_page();
        }
    }

    fn caption_words(&self, caption: &[Inline]) -> Vec<Word> {
        let mut words = Words::new(&self.fonts);
        inlines(caption, &Style::new(Font::Regular, self.body), &mut words);
        words.out
    }

    /// Sets `table`, measured as `grid`: here if it was `placed` with its
    /// headings, or else on a fresh page if it can start there and not here.
    /// A caption no page holds with the start is set as text is.
    fn table(&mut self, table: &Table, grid: &mut Grid, placed: bool) {
        self.gap(GAP);
        let together = placed || self.start_page(&table.caption, grid).is_some();
        let apart = !together && !table.caption.is_empty();
        self.holds = together;
        if !table.caption.is_empty() {
            let words = self.caption_words(&table.caption);
            self.lines(&words, self.body, Align::Center);
            self.gap(GAP / 2.0);
        }
        self.holds = false;
        if apart {
            self.start_page(&[], grid);
        }
        let held = self.take_held();
        let above = self.header(grid, &held);
        let mut row = grid.headers;
        while row < grid.starts.len() {
            let tied = grid.tied(row);
            row = tied.end;
            self.tied_rows(grid, tied, &above);
        }
        self.set_notes(&self.unset(&Foot::default(), &above), 0.0);
        self.rule(self.left, self.right, self.y, 0.8);
        self.gap(GAP);
    }

    /// `table`'s cells measured in the column, or `None`, noting why, if
    /// no page can hold them. The footnotes `cited` are before it.
    fn measure(&mut self, table: &Table, cited: HashSet<usize>) -> Option<Grid> {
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
                let mut lines = lines(broken(&self.fonts, words, width), width, self.body);
                if let Some(problem) = self.cell_notes(&mut lines, (table.id, r, c)) {
                    self.problem(problem);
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
        if let Some(note) = self.stuck(&grid, cited) {
            self.problem(Problem::NoteTooTall { note });
            return None;
        }
        grid.head = PAD + grid.whole(0..grid.headers).0;
        grid.repeats = grid.headers > 0 && grid.head <= self.page_room() / 2.0;
        Some(grid)
    }

    /// Notes the footnotes that `lines` refer to, of a cell by its table, row
    /// and column; or why no page can hold one of them.
    fn cell_notes(&mut self, lines: &mut [Line], (table, row, column): (usize, usize, usize)) -> Option<Problem> {
        // It is set with the space under it, and at first the rule above.
        let (need, room) = (lines.iter().map(|l| l.height).fold(0.0, f32::max) + 2.0 * PAD, self.page_room());
        if !fits(need, room) {
            return Some(Problem::TooTall { table, row, column, need, room });
        }
        for line in lines {
            line.notes = self.new_notes(&line.words);
        }
        None
    }

    /// The footnote that leaves `grid` unfinished, if one does: no page holds
    /// its start with a line that refers to it, and no other cell goes on to one
    /// that does. Those `cited` are set before.
    fn stuck(&self, grid: &Grid, mut cited: HashSet<usize>) -> Option<usize> {
        // The cells begun, and how many lines of each are set.
        let mut active: Vec<(usize, usize)> = Vec::new();
        for (row, starts) in grid.starts.iter().enumerate() {
            active.extend(starts.clone().map(|flow| (flow, 0)));
            let mut waits = None;
            let mut goes_on = true;
            while goes_on {
                (waits, goes_on) = (None, false);
                for (flow, next) in &mut active {
                    for line in &grid.flows[*flow].lines[*next..] {
                        let new: Vec<usize> = line.notes.iter().copied().filter(|n| !cited.contains(n)).collect();
                        if !fits(self.alone(&new, line.height + 2.0 * PAD, 0.0, 0.0), self.page_room()) {
                            // The row ends without the cells that go on.
                            let ends = grid.flows[*flow].rows.end == row + 1;
                            waits = waits.or(new.first().copied().filter(|_| ends));
                            break;
                        }
                        cited.extend(new);
                        *next += 1;
                        goes_on = true;
                    }
                }
            }
            if waits.is_some() {
                return waits;
            }
            active.retain(|&(flow, _)| grid.flows[flow].rows.end > row + 1);
        }
        None
    }

    /// Sets the rule above the table and its header, over as many pages as it
    /// takes. Returns its footnotes and those `held`, of what is over it, that
    /// are to go at the page's foot with the first row's: one that goes on
    /// leaves no room for the row under it.
    fn header(&mut self, grid: &Grid, held: &[usize]) -> Vec<usize> {
        let own = self.unset(&Foot::default(), &[held, &grid.notes(0..grid.headers)].concat());
        let (first, notes) = grid.first_lines(grid.headers);
        let here =
            |notes: &[usize], height| self.foot_here(&Foot::default(), notes, height, 0.0, self.room()).is_some();
        if here(&[&own[..], &notes].concat(), grid.head + first) {
            self.whole_header(grid);
            return own;
        }
        if grid.headers > 0 && here(&own, grid.head) {
            self.whole_header(grid);
            self.set_notes(&own, 0.0);
            return Vec::new();
        }
        self.set_notes(&self.unset(&Foot::default(), held), 0.0);
        let (first, notes) = grid.first_lines(0);
        while self.started() && self.foot_here(&Foot::default(), &notes, PAD + first, 0.0, self.room()).is_none() {
            self.new_page();
        }
        self.top_rule();
        let mut at = Progress::at(0);
        while at.row < grid.headers {
            let share = grid.fill(&mut at, grid.headers, &self.space(self.page_room(), self.page_room(), &[]));
            self.draw_share(grid, &share);
            if at.row < grid.headers {
                self.new_page();
            }
        }
        self.header_rule(grid);
        Vec::new()
    }

    /// Sets the header on this page, without its footnotes.
    fn whole_header(&mut self, grid: &Grid) {
        self.top_rule();
        self.draw_share(grid, &grid.all(0..grid.headers));
        self.header_rule(grid);
    }

    fn top_rule(&mut self) {
        let top = self.take(PAD);
        self.rule(self.left, self.right, top, 0.8);
    }

    fn header_rule(&mut self, grid: &Grid) {
        if grid.headers > 0 {
            self.rule(self.left, self.right, self.y + PAD / 2.0, 0.5);
        }
    }

    /// Sets the `rows` a merged cell ties, or one alone, where they are if
    /// they fit there, or on a fresh page if they fit that; or else over as
    /// many pages as they take, from here on. The first have `above`, the
    /// header's footnotes, with theirs.
    fn tied_rows(&mut self, grid: &mut Grid, rows: Range<usize>, above: &[usize]) {
        let fresh = self.page_room() - if grid.repeats { grid.head } else { 0.0 };
        // The first stay under the header.
        let first = rows.start == grid.headers;
        let space = if self.foot.is_empty() { 0.0 } else { FOOT_GAP };
        let mut page = if first { self.room() + space } else { fresh };
        self.weigh(grid, rows.clone(), page, above);
        let mut at = Progress::at(rows.start);
        if !first && let Some(need) = self.need(grid, rows.clone(), fresh) {
            let here = self.together(grid, rows.clone(), &Foot::default(), fresh);
            if !here.is_some_and(|(height, foot)| fits(height + self.room_for(&foot), self.room())) {
                self.next_page(grid, &at, fresh, need);
            }
        }
        loop {
            let share = grid.fill(&mut at, rows.end, &self.space(fresh, page, above));
            self.draw_share(grid, &share);
            if at.row >= rows.end {
                break;
            }
            if first {
                page = fresh;
                self.weigh(grid, at.row + usize::from(at.begun)..rows.end, page, &[]);
            }
            // Rows that are to begin are whole there if they can be.
            let all = if at.row == rows.start { self.need(grid, rows.clone(), fresh) } else { None };
            let need = all.or_else(|| self.need(grid, at.row..at.row + 1, fresh)).filter(|_| !at.begun);
            self.next_page(grid, &at, fresh, need.unwrap_or(0.0));
        }
    }

    /// Goes on from `at` on a new page, which has `fresh` for the rows under
    /// the header; it is there again unless what is due wouldn't fit. Goes past
    /// pages on which footnotes that go on leave no room for that, or for
    /// `need` of the rows.
    fn next_page(&mut self, grid: &Grid, at: &Progress, fresh: f32, need: f32) {
        self.new_page();
        let due = self.due(grid, at, fresh);
        let repeats = grid.repeats && fits(grid.head + due, self.page_room());
        let need = need.max(due) + if repeats { grid.head } else { 0.0 };
        while self.started() && !fits(need, self.room()) {
            self.new_page();
        }
        if repeats {
            self.whole_header(grid);
        }
    }

    /// Draws `share` from here down, if there is any of it, its footnotes at
    /// the page's foot. Its room is taken at once, before its text is drawn:
    /// what is behind the lines, a callout's color, is drawn as room is taken.
    fn draw_share(&mut self, grid: &Grid, share: &Share) {
        if share.depth == 0.0 {
            return;
        }
        let top = self.take(share.depth);
        self.set_notes(&share.foot.notes, 0.0);
        for &(flow, line, depth) in &share.lines {
            let Flow { x: (left, right), align, lines, .. } = &grid.flows[flow];
            let Line { words, height, below, .. } = &lines[line];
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

    /// What this page has for rows, the next one having `fresh`; the first
    /// have `above`, the header's footnotes, with theirs.
    fn space<'a>(&'a self, fresh: f32, page: f32, above: &'a [usize]) -> Space<'a> {
        Space { room: self.room(), fresh, page, layout: Some(self), above }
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
        Line { words, height, below, notes: Vec::new(), over: height + PAD }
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
