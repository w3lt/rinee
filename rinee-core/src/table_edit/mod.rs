//! Editing a table where it is drawn: finding its cells, going from one to
//! another, and when its source shows instead.
//!
//! Everything here is a pure function of a [`State`], as in [`edit`](crate::edit).

pub mod ops;
pub mod text;

use std::ops::Range;

use rinc::ast::{Block, BlockKind, Cell, CellPlace, Grid, GridRow, Span, Table};
use rinc::scope::ScopeKind;

use crate::edit::{Scratch, line_start};
use crate::session::{CellSpan, Edit, EditKind, Selection, Slot, State};

/// A way to go from a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Up,
    Down,
    Left,
    Right,
}

/// What of a table: its rows or its columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Rows,
    Columns,
}

/// A rectangle of cells.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rect {
    pub rows: Range<usize>,
    pub columns: Range<usize>,
}

impl Rect {
    pub fn holds(&self, slot: Slot) -> bool {
        self.rows.contains(&slot.row) && self.columns.contains(&slot.column)
    }
}

/// The table whose source `pos` is in, its ends included, in a callout too.
pub fn table_at(st: &State, pos: usize) -> Option<(&Span, &Table)> {
    fn find(blocks: &[Block], pos: usize) -> Option<(&Span, &Table)> {
        let b = blocks.iter().find(|b| b.span.start <= pos && pos <= b.span.end)?;
        match &b.kind {
            BlockKind::Table(t) => Some((&b.span, t)),
            BlockKind::Container { blocks, .. } => find(blocks, pos),
            _ => None,
        }
    }
    find(&st.analysis().document().blocks, pos)
}

/// The cell `pos` is in, and its place: one drawn, that its row's source
/// has, from separator to separator.
pub fn cell_at(st: &State, pos: usize) -> Option<(Slot, &Cell)> {
    let grid = table_at(st, pos)?.1.grid()?;
    let row = grid.rows.partition_point(|r| r.span.end < pos);
    let cells = grid.rows.get(row)?;
    let column = cells.cells.iter().position(|c| c.extent.start <= pos && pos <= c.extent.end)?;
    let cell = &cells.cells[column];
    (matches!(cell.place, CellPlace::Own { .. }) && written(cells, column)).then_some((Slot { row, column }, cell))
}

/// Whether `row`'s source has its cell `column`: one of too few cells is
/// drawn with those it lacks empty, each where its last ends.
pub fn written(row: &GridRow, column: usize) -> bool {
    column == 0 || row.cells[column].extent.start > row.cells[column - 1].extent.end
}

/// What a cell that `row` lacks stands for: what follows its last one, its
/// `)`.
pub fn missing(row: &GridRow, column: usize) -> Span {
    let at = row.cells[column].extent.start;
    at..row.span.end.max(at)
}

/// Where the caption shown over the table `t` at `span` is written, or its
/// number alone: its `@table(`.
pub fn captioned(span: &Span, t: &Table) -> Span {
    t.caption.as_ref().map_or(span.start..span.start + "@table(".len(), |c| c.span().clone())
}

/// A table's cells by their places, however it is written.
#[derive(Clone, Copy, Debug)]
pub struct Shape<'a> {
    pub rows: usize,
    pub columns: usize,
    pub headers: usize,
    /// Its merged cells; a file's table has none.
    grid: Option<&'a Grid>,
}

impl<'a> Shape<'a> {
    pub fn of(grid: &'a Grid) -> Self {
        Shape { rows: grid.rows.len(), columns: grid.columns, headers: grid.headers, grid: Some(grid) }
    }

    /// Of a table drawing `rows` rows of a file, the first its header.
    pub fn of_file(rows: usize, columns: usize) -> Shape<'static> {
        Shape { rows, columns, headers: 1, grid: None }
    }

    /// The first cell of the merged one `slot` is in, or `slot`.
    pub fn own(&self, slot: Slot) -> Slot {
        match self.grid.map(|g| g.rows[slot.row].cells[slot.column].place) {
            Some(CellPlace::Joined { row, column }) => Slot { row, column },
            _ => slot,
        }
    }

    /// The rectangle of the cell drawn at `slot`.
    pub fn extent(&self, slot: Slot) -> Rect {
        let Slot { row, column } = self.own(slot);
        let (columns, rows) = match self.grid.map(|g| g.rows[row].cells[column].place) {
            Some(CellPlace::Own { columns, rows }) => (columns, rows),
            _ => (1, 1),
        };
        Rect { rows: row..row + rows, columns: column..column + columns }
    }

    /// The cell next to `from`'s, past all of it; `None` at the table's edge.
    pub fn step(&self, from: Slot, dir: Dir) -> Option<Slot> {
        let Rect { rows, columns } = self.extent(from);
        let to = match dir {
            Dir::Up => Slot { row: rows.start.checked_sub(1)?, column: from.column },
            Dir::Down => Slot { row: rows.end, column: from.column },
            Dir::Left => Slot { row: from.row, column: columns.start.checked_sub(1)? },
            Dir::Right => Slot { row: from.row, column: columns.end },
        };
        (to.row < self.rows && to.column < self.columns).then(|| self.own(to))
    }

    /// The next cell drawn, or the one before with `back`, row by row.
    pub fn tab(&self, from: Slot, back: bool) -> Option<Slot> {
        let at = from.row * self.columns + from.column;
        let slot = |i: usize| Slot { row: i / self.columns, column: i % self.columns };
        let drawn = |s: &Slot| self.own(*s) == *s;
        if back {
            (0..at).rev().map(slot).find(drawn)
        } else {
            (at + 1..self.rows * self.columns).map(slot).find(drawn)
        }
    }

    /// The rectangle `cells` selects, which cuts through no merged cell.
    pub fn rect(&self, cells: CellSpan) -> Rect {
        let CellSpan { anchor: a, head: h } = self.clamp(cells);
        let mut rect = Rect {
            rows: a.row.min(h.row)..a.row.max(h.row) + 1,
            columns: a.column.min(h.column)..a.column.max(h.column) + 1,
        };
        loop {
            let mut grown = rect.clone();
            for slot in rect.rows.clone().flat_map(|row| rect.columns.clone().map(move |column| Slot { row, column })) {
                let cell = self.extent(slot);
                grown.rows = grown.rows.start.min(cell.rows.start)..grown.rows.end.max(cell.rows.end);
                grown.columns = grown.columns.start.min(cell.columns.start)..grown.columns.end.max(cell.columns.end);
            }
            if grown == rect {
                return rect;
            }
            rect = grown;
        }
    }

    /// The table's rows or columns in the smallest runs that can move
    /// without tearing a merged cell. None is over the header's end, as no
    /// merged cell is.
    pub fn blocks(&self, axis: Axis) -> Vec<Range<usize>> {
        let count = if axis == Axis::Rows { self.rows } else { self.columns };
        // Whether each holds on to the one before it.
        let mut held = vec![false; count];
        for (r, row) in self.grid.iter().flat_map(|g| g.rows.iter().enumerate()) {
            for (c, cell) in row.cells.iter().enumerate() {
                if let CellPlace::Own { columns, rows } = cell.place {
                    let (at, long) = if axis == Axis::Rows { (r, rows) } else { (c, columns) };
                    held[at + 1..at + long].fill(true);
                }
            }
        }
        let starts: Vec<usize> = (0..count).filter(|&i| !held[i]).collect();
        let ends = starts.iter().skip(1).copied().chain([count]);
        starts.iter().zip(ends).map(|(&start, end)| start..end).collect()
    }

    /// All that moves when the rows or columns `touched` do, tearing no
    /// merged cell, and where it can go: before each of these, or after the
    /// last. Rows stay on their side of the header's end; both together go
    /// nowhere.
    pub fn places(&self, axis: Axis, touched: &Range<usize>) -> (Range<usize>, Vec<usize>) {
        let blocks = self.blocks(axis);
        let mut run = touched.clone();
        for b in blocks.iter().filter(|b| b.start < touched.end && touched.start < b.end) {
            run = run.start.min(b.start)..run.end.max(b.end);
        }
        let headers = if axis == Axis::Rows { self.headers } else { 0 };
        let borders = blocks.iter().map(|b| b.start).chain(blocks.last().map(|b| b.end));
        let places = if run.start >= headers {
            borders.filter(|to| *to >= headers).collect()
        } else if run.end <= headers {
            borders.filter(|to| *to <= headers).collect()
        } else {
            Vec::new()
        };
        (run, places)
    }

    /// `cells` with the corners past its last row or column on it.
    pub fn clamp(&self, cells: CellSpan) -> CellSpan {
        let clamp = |s: Slot| Slot { row: s.row.min(self.rows - 1), column: s.column.min(self.columns - 1) };
        CellSpan { anchor: clamp(cells.anchor), head: clamp(cells.head) }
    }
}

/// Where the caret goes out of a table.
pub enum Left {
    Caret(usize),
    /// To an empty line, added as there was no place for it.
    Add(Edit),
}

/// Out of the table at `span`, to the nearest place for a caret `after` it
/// or before it, in what holds the table: another table's nearest cell, or
/// the line there. The first or last thing there gets an empty line.
pub fn leave(st: &State, span: &Span, after: bool) -> Left {
    let (text, doc) = (st.text(), st.analysis().document());
    let (blocks, holder) = beside(&doc.blocks, None, span);
    let at = blocks.iter().position(|b| b.span == *span);
    let add = |at: usize, caret: usize| {
        let mut buf = Scratch::new(st);
        buf.replace_with_selection(at..at, "\n", Selection::caret(caret), EditKind::Other);
        Left::Add(buf.edit(st))
    };
    // The callout's own delimiters, if it is in one.
    let scope = holder.and_then(|h| {
        let mut scopes = st.analysis().scopes().iter();
        scopes.find(|s| s.kind == ScopeKind::Container && s.open.start >= h.span.start)
    });
    let line_end = |pos: usize| text[pos..].find('\n').map_or(text.len(), |n| pos + n);
    if after {
        let next = at.and_then(|i| blocks.get(i + 1)).filter(|b| b.span.start == span.end + 1);
        let closer = scope.and_then(|s| s.close.as_ref()).map(|c| line_start(text, c.start));
        if span.end == text.len() || closer == Some(span.end + 1) {
            return add(span.end, span.end + 1);
        }
        Left::Caret(next.and_then(|b| outer_cell(b, false)).unwrap_or(span.end + 1))
    } else {
        let start = line_start(text, span.start);
        let before = at.and_then(|i| blocks[..i].last()).filter(|b| b.span.end + 1 == start);
        if start == 0 || scope.is_some_and(|s| line_end(s.open.end) + 1 == start) {
            return add(start, start);
        }
        Left::Caret(before.and_then(|b| outer_cell(b, true)).unwrap_or(start - 1))
    }
}

/// The blocks among which the one at `span` is, and the callout they are in.
fn beside<'a>(blocks: &'a [Block], holder: Option<&'a Block>, span: &Span) -> (&'a [Block], Option<&'a Block>) {
    let around = blocks.iter().find(|b| b.span.start <= span.start && span.end <= b.span.end);
    match around {
        Some(b) if let BlockKind::Container { blocks, .. } = &b.kind => beside(blocks, Some(b), span),
        _ => (blocks, holder),
    }
}

/// The start of the text of the first cell of a table, or the end of its
/// `last`'s.
fn outer_cell(b: &Block, last: bool) -> Option<usize> {
    let BlockKind::Table(t) = &b.kind else { return None };
    let mut cells = texts(t.grid()?);
    if last { cells.last().map(|s| s.end) } else { cells.next().map(|s| s.start) }
}

/// The text of each cell to edit, in reading order.
fn texts(grid: &Grid) -> impl Iterator<Item = &Span> {
    grid.rows.iter().flat_map(|row| {
        let drawn = |c: &usize| matches!(row.cells[*c].place, CellPlace::Own { .. }) && written(row, *c);
        (0..row.cells.len()).filter(drawn).map(|c| &row.cells[c].span)
    })
}

/// The place for a caret in a cell nearest to `pos`, which is in a table's
/// source: there, or at the end of the cell before it, or in the first.
/// `None` if the table has none.
pub fn nearest_cell(st: &State, pos: usize) -> Option<usize> {
    if cell_at(st, pos).is_some() {
        return Some(text::place(st, pos));
    }
    let grid = table_at(st, pos)?.1.grid()?;
    let before = texts(grid).take_while(|s| s.start <= pos).last().map(|s| s.end);
    before.or_else(|| texts(grid).next().map(|s| s.start))
}

/// Where the caret is in a document just opened: at its start, or in the
/// first cell of the table there.
pub fn first_place(st: &State) -> usize {
    let first = st.analysis().document().blocks.first().filter(|b| b.span.start == 0);
    first.and_then(|b| outer_cell(b, false)).unwrap_or(0)
}

/// The selection `sel` of text as the editor keeps it, where tables are
/// drawn: one from a cell to another is of cells, and one with an end in a
/// table and the other out of it takes all of it. The table starting at
/// `open` shows its source, which is text.
pub fn normal(st: &State, sel: Selection, open: Option<usize>) -> Selection {
    if sel.is_empty() || sel.cells.is_some() {
        return sel;
    }
    let inside = |pos: usize| {
        table_at(st, pos).map(|(span, _)| span).filter(|s| s.start < pos && pos < s.end && open != Some(s.start))
    };
    let (anchor, head) = (inside(sel.anchor), inside(sel.head));
    if anchor.is_some() && anchor == head {
        match (cell_at(st, sel.anchor), cell_at(st, sel.head)) {
            (Some((a, _)), Some((h, _))) if a == h => return sel,
            (Some((a, cell)), Some((h, _))) => {
                return Selection::of_cells(cell.span.end, CellSpan { anchor: a, head: h });
            }
            _ => {}
        }
    }
    let forward = sel.anchor <= sel.head;
    let to = |pos: usize, table: Option<&Span>, start: bool| match table {
        Some(span) if start => span.start,
        Some(span) => span.end,
        None => pos,
    };
    Selection::new(to(sel.anchor, anchor, forward), to(sel.head, head, !forward))
}

/// How the state came to be, for [`open_table`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Came {
    /// The selection moved, or a table's own action was done.
    Moved,
    /// The text changed where the caret was in a drawn table's cell.
    EditedInCell,
    /// It changed where it was not.
    EditedOutside,
}

/// The start of the table that shows its source, which `was` that of the
/// one before. One does while the selection is in it, once opened; when it
/// is in no single cell of it, such as in its caption; or when it is being
/// written by hand.
pub fn open_table(st: &State, was: Option<usize>, came: Came) -> Option<usize> {
    let sel = st.selection();
    let range = sel.range();
    let (start, end) = (table_at(st, range.start), table_at(st, range.end));
    if sel.cells.is_some() {
        return None;
    }
    if was.is_some() && [&start, &end].iter().any(|t| t.is_some_and(|(span, _)| Some(span.start) == was)) {
        return was;
    }
    let span = start?.0;
    if end?.0 != span || range == *span {
        return None;
    }
    let slot = |pos: usize| cell_at(st, pos).map(|(slot, _)| slot);
    let in_cell = slot(range.start).is_some() && slot(range.start) == slot(range.end);
    (!in_cell || came == Came::EditedOutside).then_some(span.start)
}

#[cfg(test)]
pub(crate) mod random;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::session::{Session, SessionId};

    pub const T: &str = "@table()\n@header(a; b; <)\n@row(1; 2; 3)\n@row(^; ^; 4)\n@end(table)";

    /// A session of `marked` without its `‸`: one is the caret, two the ends
    /// of a selection.
    pub fn session(marked: &str) -> Session {
        let parts: Vec<&str> = marked.split('‸').collect();
        let mut s = Session::new(SessionId(1), parts.concat());
        let at = parts[0].len();
        let head = if parts.len() > 2 { at + parts[1].len() } else { at };
        s.set_selection(Selection::new(at, head));
        s
    }

    pub fn st(marked: &str) -> State {
        session(marked).state()
    }

    /// `st`'s text, its caret or selection marked `‸`.
    pub fn marked(st: &State) -> String {
        let (mut text, r) = (st.text().to_owned(), st.selection().range());
        if !r.is_empty() {
            text.insert(r.end, '‸');
        }
        text.insert(r.start, '‸');
        text
    }

    pub fn slot(row: usize, column: usize) -> Slot {
        Slot { row, column }
    }

    pub fn cells(anchor: (usize, usize), head: (usize, usize)) -> CellSpan {
        CellSpan { anchor: slot(anchor.0, anchor.1), head: slot(head.0, head.1) }
    }

    /// The grid of the table `st` starts with.
    pub fn grid(st: &State) -> &Grid {
        table_at(st, 0).unwrap().1.grid().unwrap()
    }

    #[test]
    fn a_place_in_a_tables_source_has_a_nearest_cell() {
        let near = |marked: &str| {
            let st = st(marked);
            let pos = nearest_cell(&st, st.selection().head)?;
            Some(self::marked(&st).replace('‸', "")).map(|mut t| {
                t.insert(pos, '‸');
                t
            })
        };
        let is = |before: &str, after: &str| assert_eq!(near(before).as_deref(), Some(after));
        is("@table()\n@header(a‸b; c)\n@end(table)", "@table()\n@header(a‸b; c)\n@end(table)");
        is("@ta‸ble()\n@header(ab; c)\n@end(table)", "@table()\n@header(‸ab; c)\n@end(table)");
        is("@table()\n@header(ab; c)\n@row(1; 2)\n@en‸d(table)", "@table()\n@header(ab; c)\n@row(1; 2‸)\n@end(table)");
        is("@table()\n@header(ab; <)\n@ro‸w(1; 2)\n@end(table)", "@table()\n@header(ab‸; <)\n@row(1; 2)\n@end(table)");
        is("@table()\n@header(ab; <‸)\n@row(1; 2)\n@end(table)", "@table()\n@header(ab‸; <)\n@row(1; 2)\n@end(table)");
        assert_eq!(near("@table()‸"), None);
        assert_eq!(near("a‸"), None);
    }

    #[test]
    fn a_document_starting_with_a_table_opens_in_its_first_cell() {
        assert_eq!(first_place(&st(T)), "@table()\n@header(".len());
        assert_eq!(first_place(&st("@table()\n@header(; b)\n@end(table)")), "@table()\n@header(".len());
        for text in ["", "a\n\n@table()\n@header(b)\n@end(table)", "@table()\n", "@table(\"a.csv\")"] {
            assert_eq!(first_place(&st(text)), 0, "{text}");
        }
    }

    #[test]
    fn cells_are_found_by_place() {
        let st = st(T);
        let at = |what: &str, plus: usize| {
            let pos = T.find(what).unwrap() + plus;
            cell_at(&st, pos).map(|(slot, cell)| ((slot.row, slot.column), &T[cell.span.clone()]))
        };
        assert_eq!(at("b; <", 0), Some(((0, 1), "b")));
        // Before a `;` is the end of its left cell; after it, its right one.
        assert_eq!(at("; 2", 0), Some(((1, 0), "1")));
        assert_eq!(at("; 2", 1), Some(((1, 1), "2")));
        assert_eq!(at("3)", 1), Some(((1, 2), "3")));
        assert_eq!(at("@row", 0), None);
        assert_eq!(at("<", 0), None, "a cell joined to another");
        assert_eq!(at("@end", 0), None);
        assert_eq!(table_at(&st, T.len()).unwrap().0, &(0..T.len()));
        let callout = "a\n\n@callout(note)\n@table()\n@header(x‸)\n@end(table)\n@end(callout)";
        let st = super::tests::st(callout);
        assert_eq!(cell_at(&st, st.selection().head).unwrap().0, slot(0, 0));
        assert!(table_at(&st, 0).is_none());
    }

    #[test]
    fn a_cell_a_short_row_lacks_is_not_written() {
        for (row, want) in [("@row(1)", false), ("@row(1;)", true), ("@row()", false)] {
            let st = st(&format!("@table()\n@header(a; b)\n{row}\n@end(table)"));
            let row = &grid(&st).rows[1];
            assert_eq!((written(row, 0), written(row, 1)), (true, want));
            let after = row.cells[1].extent.start;
            assert_eq!(cell_at(&st, after).map(|(s, _)| s.column), Some(usize::from(want)));
        }
    }

    #[test]
    fn steps_go_past_a_merged_cell() {
        let st = st(T);
        let shape = Shape::of(grid(&st));
        assert_eq!(shape.step(slot(1, 0), Dir::Down), None);
        assert_eq!(shape.step(slot(0, 1), Dir::Down), Some(slot(1, 1)));
        assert_eq!(shape.step(slot(2, 2), Dir::Left), Some(slot(1, 1)));
        assert_eq!(shape.step(slot(0, 1), Dir::Right), None);
        assert_eq!(shape.step(slot(2, 2), Dir::Up), Some(slot(1, 2)));
        assert_eq!(shape.step(slot(1, 2), Dir::Up), Some(slot(0, 1)));
        assert_eq!(shape.step(slot(0, 0), Dir::Up), None);
        assert_eq!(shape.step(slot(1, 0), Dir::Left), None);
        let file = Shape::of_file(3, 2);
        assert_eq!((file.headers, file.step(slot(1, 0), Dir::Right)), (1, Some(slot(1, 1))));
    }

    #[test]
    fn tab_goes_by_cells_drawn() {
        let st = st(T);
        let shape = Shape::of(grid(&st));
        let order = [(0, 0), (0, 1), (1, 0), (1, 1), (1, 2), (2, 2)].map(|(r, c)| slot(r, c));
        for (from, to) in order.iter().zip(&order[1..]) {
            assert_eq!((shape.tab(*from, false), shape.tab(*to, true)), (Some(*to), Some(*from)));
        }
        assert_eq!((shape.tab(order[5], false), shape.tab(order[0], true)), (None, None));
        assert_eq!(Shape::of_file(2, 2).tab(slot(0, 1), false), Some(slot(1, 0)));
    }

    #[test]
    fn a_rectangle_grows_over_merged_cells() {
        let st = st(T);
        let shape = Shape::of(grid(&st));
        assert_eq!(shape.rect(cells((1, 2), (2, 1))), Rect { rows: 1..3, columns: 1..3 });
        assert_eq!(shape.rect(cells((0, 0), (0, 0))), Rect { rows: 0..1, columns: 0..1 });
        // One it grows over makes it grow over another.
        assert_eq!(shape.rect(cells((0, 2), (1, 2))), Rect { rows: 0..3, columns: 1..3 });
        assert_eq!(shape.clamp(cells((9, 1), (1, 9))), cells((2, 1), (1, 2)));
    }

    #[test]
    fn blocks_tear_no_merge() {
        let st = st(T);
        let shape = Shape::of(grid(&st));
        assert_eq!(shape.blocks(Axis::Rows), [0..1, 1..3]);
        assert_eq!(shape.blocks(Axis::Columns), [0..1, 1..3]);
        assert_eq!(Shape::of_file(2, 2).blocks(Axis::Columns), [0..1, 1..2]);
    }

    /// Where leaving the table around the caret of `text` goes.
    fn left(text: &str, after: bool) -> String {
        let mut s = session(text);
        let state = s.state();
        let span = table_at(&state, state.selection().head).unwrap().0;
        match leave(&state, span, after) {
            Left::Caret(at) => s.set_selection(Selection::caret(at)),
            Left::Add(e) => drop(s.commit(e.change, e.kind).unwrap()),
        }
        marked(&s.state())
    }

    #[test]
    fn leaving_goes_to_the_nearest_place() {
        let (x, t) = ("@table()\n@header(‸x)\n@end(table)", "@table()\n@header(x)\n@end(table)");
        assert_eq!(left(&format!("a\n{x}\nb"), true), format!("a\n{t}\n‸b"));
        assert_eq!(left(&format!("a\n{x}\nb"), false), format!("a‸\n{t}\nb"));
        assert_eq!(left(&format!("a\n\n{x}\n\nb"), true), format!("a\n\n{t}\n‸\nb"));
        assert_eq!(left(&format!("a\n\n{x}\n\nb"), false), format!("a\n‸\n{t}\n\nb"));
        assert_eq!(left(x, true), format!("{t}\n‸"));
        assert_eq!(left(x, false), format!("‸\n{t}"));
        // Into another table, right beside it.
        assert_eq!(left(&format!("{x}\n{t}"), true), format!("{t}\n@table()\n@header(‸x)\n@end(table)"));
        assert_eq!(left(&format!("{t}\n{x}"), false), format!("@table()\n@header(x‸)\n@end(table)\n{t}"));
    }

    #[test]
    fn leaving_a_table_in_a_callout_stays_in_it() {
        let (x, t) = ("@table()\n@header(‸x)\n@end(table)", "@table()\n@header(x)\n@end(table)");
        let alone = format!("a\n\n@callout(note)\n{x}\n@end(callout)\n\nb");
        assert_eq!(left(&alone, true), format!("a\n\n@callout(note)\n{t}\n‸\n@end(callout)\n\nb"));
        assert_eq!(left(&alone, false), format!("a\n\n@callout(note)\n‸\n{t}\n@end(callout)\n\nb"));
        let among = format!("@callout(note)\nc\n\n{x}\n\nd\n@end(callout)");
        assert_eq!(left(&among, true), format!("@callout(note)\nc\n\n{t}\n‸\nd\n@end(callout)"));
        assert_eq!(left(&among, false), format!("@callout(note)\nc\n‸\n{t}\n\nd\n@end(callout)"));
        let titled = format!("@callout(note)\n@title(Hint)\n{x}\n@end(callout)");
        assert_eq!(left(&titled, false), format!("@callout(note)\n@title(Hint)‸\n{t}\n@end(callout)"));
    }

    /// What the selection of `text` is kept as.
    fn kept(text: &str, open: Option<usize>) -> (String, Option<CellSpan>) {
        let mut s = session(text);
        let sel = normal(&s.state(), s.state().selection(), open);
        s.set_selection(sel);
        (marked(&s.state()), sel.cells)
    }

    #[test]
    fn a_selection_into_a_table_takes_all_of_it() {
        let t = "@table()\n@header(x)\n@end(table)";
        for text in [
            "a‸b\n@table()\n@header(‸x)\n@end(table)\nc",
            "a‸b\n@table()\n@header(x)\n@end(table)‸\nc",
            "a‸b\n@tab‸le()\n@header(x)\n@end(table)\nc",
        ] {
            assert_eq!(kept(text, None), (format!("a‸b\n{t}‸\nc"), None));
        }
        assert_eq!(kept("a\n@table()\n@header(x‸)\n@end(table)\nb‸c", None).0, format!("a\n‸{t}\nb‸c"));
        // Up to it, and not into it.
        assert_eq!(kept(&format!("‸a\n‸{t}"), None).0, format!("‸a\n‸{t}"));
        // Its anchor stays its anchor.
        let st = st("a‸b\n@table()\n@header(‸x)\n@end(table)\nc");
        let back = Selection::new(st.selection().head, st.selection().anchor);
        assert_eq!(normal(&st, back, None), Selection::new(3 + t.len(), 1));
        // Its source, when that shows, is text.
        let open = "a‸b\n@table()\n@header(‸x)\n@end(table)\nc";
        assert_eq!(kept(open, Some(3)).0, open);
    }

    #[test]
    fn a_selection_over_two_cells_is_of_cells() {
        let over = "@table()\n@header(a; b)\n@row(‸one; tw‸o)\n@end(table)";
        let (at, span) = kept(over, None);
        assert_eq!(span, Some(cells((1, 0), (1, 1))));
        assert_eq!(at, "@table()\n@header(a; b)\n@row(one‸; two)\n@end(table)");
        assert_eq!(kept(over, Some(0)), (over.to_owned(), None));
        let within = "@table()\n@header(a; b)\n@row(‸on‸e; two)\n@end(table)";
        assert_eq!(kept(within, None), (within.to_owned(), None));
    }

    #[test]
    fn a_table_is_open_as_source_only_when_it_should_be() {
        let open = |text: &str, was, came| {
            let st = st(text);
            open_table(&st, was, came)
        };
        let cell = "a\n@table(caption=\"c\")\n@header(x‸)\n@end(table)\nb";
        assert_eq!(open(cell, None, Came::Moved), None);
        assert_eq!(open(cell, None, Came::EditedInCell), None);
        assert_eq!(open(cell, None, Came::EditedOutside), Some(2), "one written by hand");
        assert_eq!(open(cell, Some(2), Came::Moved), Some(2), "one open stays so");
        assert_eq!(open(cell, Some(0), Came::Moved), None, "another was");
        let caption = "a\n@table(caption=\"c‸\")\n@header(x)\n@end(table)\nb";
        assert_eq!(open(caption, None, Came::Moved), Some(2));
        assert_eq!(open("@table()\n@header(x)\n@end(table)‸", None, Came::Moved), Some(0));
        assert_eq!(open("@table()\n@header(x)\n@row(1; ‸2)\n@end(table)", None, Came::Moved), Some(0), "not drawn");
        let gone = "a\n@table()\n@header(x)\n@end(table)\nb‸";
        assert_eq!(open(gone, Some(2), Came::Moved), None);
        assert_eq!(open(gone, None, Came::EditedOutside), None);
        let all = "‸a\n@table()\n@header(x)\n@end(table)\nb‸";
        assert_eq!(open(all, None, Came::Moved), None);
        assert_eq!(open("‸@table()\n@header(x)\n@end(table)‸", None, Came::Moved), None, "all of it is selected");
        assert_eq!(open("@table()\n@header(‸x; y‸)\n@end(table)", None, Came::Moved), Some(0), "text over two cells");
        let mut s = session(cell);
        s.set_selection(Selection::of_cells(s.state().selection().head, cells((0, 0), (0, 0))));
        assert_eq!(open_table(&s.state(), None, Came::Moved), None);
    }

    #[test]
    fn random_tables_have_no_error() {
        let (mut seed, mut merged) = (1, 0);
        for _ in 0..2_000 {
            let text = random::table(&mut seed);
            let st = st(&text);
            assert!(st.analysis().diagnostics().is_empty(), "{text}\n{:?}", st.analysis().diagnostics());
            assert_eq!(table_at(&st, 0).unwrap().0, &(0..text.len()), "{text}");
            merged += usize::from(grid(&st).cells().any(|c| c.place != CellPlace::ONE));
        }
        assert!(merged > 300, "{merged}");
    }
}
