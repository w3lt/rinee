//! A table's rows and columns, changed where the table is written: what an
//! operation leaves as it is keeps its spacing and its line breaks.

use std::collections::HashMap;
use std::ops::Range;

use rinc::ast::{Align, Caption, CellPlace, Grid, Quoted, Span, Table, TableContent, TableFile};
use rinc::scope::ScopeKind;

use super::{Axis, Rect, Shape, cell_at, table_at, text};
use crate::session::{CellSpan, Change, Edit, EditKind, Replace, Selection, Slot, State};

/// What can be done to a table's rows, columns and cells. Each acts on all
/// that the cells selected touch, or the caret's cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    InsertRow {
        below: bool,
    },
    InsertColumn {
        after: bool,
    },
    /// A last row, the caret in its first cell.
    AppendRow,
    AppendColumn,
    DeleteRows,
    DeleteColumns,
    /// Past the next rows that can move without tearing a merged cell.
    MoveRows {
        down: bool,
    },
    MoveColumns {
        right: bool,
    },
    /// To before a row, or after the last.
    PlaceRows {
        before: usize,
    },
    PlaceColumns {
        before: usize,
    },
    Align(Align),
    Merge,
    Split,
    Clear,
    DeleteTable,
}

impl Op {
    /// What was done, as the status bar says it.
    pub fn done(self) -> &'static str {
        match self {
            Op::InsertRow { .. } | Op::AppendRow => "Row inserted.",
            Op::InsertColumn { .. } | Op::AppendColumn => "Column inserted.",
            Op::DeleteRows => "Rows deleted.",
            Op::DeleteColumns => "Columns deleted.",
            Op::MoveRows { .. } | Op::PlaceRows { .. } => "Rows moved.",
            Op::MoveColumns { .. } | Op::PlaceColumns { .. } => "Columns moved.",
            Op::Align(_) => "Columns aligned.",
            Op::Merge => "Cells merged.",
            Op::Split => "Cells split.",
            Op::Clear => "Cells cleared.",
            Op::DeleteTable => "Table deleted.",
        }
    }

    fn moves_columns(self) -> bool {
        matches!(self, Op::MoveColumns { .. } | Op::PlaceColumns { .. })
    }
}

pub const NO_TABLE: &str = "Put the caret in a table.";
const ERRORS: &str = "Fix the table's errors first: Edit Source shows them.";
const LAST_HEADER: &str = "A table keeps a header row.";
const LAST_COLUMN: &str = "A table keeps a column.";
const EDGE: &str = "It is at the edge already.";
const ONE_CELL: &str = "Select more than one cell to merge.";
const SECTIONS: &str = "A header and the rows under it can't be merged.";
const NOT_MERGED: &str = "This cell isn't merged.";
const FILE: &str = "A CSV file's rows and cells can't be changed here.";
const NAMES: &str = "The file's columns need names of their own to be moved or deleted.";

/// What a table's menu does, in its order: each one's id and title.
pub const ACTIONS: &[(&str, &str)] = &[
    ("source", "Edit Source"),
    ("row_above", "Insert Row Above"),
    ("row_below", "Insert Row Below"),
    ("column_before", "Insert Column Before"),
    ("column_after", "Insert Column After"),
    ("delete_rows", "Delete Rows"),
    ("delete_columns", "Delete Columns"),
    ("row_up", "Move Row Up"),
    ("row_down", "Move Row Down"),
    ("column_left", "Move Column Left"),
    ("column_right", "Move Column Right"),
    ("align_left", "Align Left"),
    ("align_center", "Align Center"),
    ("align_right", "Align Right"),
    ("merge", "Merge Cells"),
    ("split", "Split Cells"),
    ("select_row", "Select Row"),
    ("select_column", "Select Column"),
    ("select_table", "Select Table"),
    ("delete_table", "Delete Table"),
];

/// The operation of one of [`ACTIONS`]; `None` for those that change only
/// what shows or is selected.
pub fn action(id: &str) -> Option<Op> {
    Some(match id {
        "row_above" => Op::InsertRow { below: false },
        "row_below" => Op::InsertRow { below: true },
        "column_before" => Op::InsertColumn { after: false },
        "column_after" => Op::InsertColumn { after: true },
        "delete_rows" => Op::DeleteRows,
        "delete_columns" => Op::DeleteColumns,
        "row_up" => Op::MoveRows { down: false },
        "row_down" => Op::MoveRows { down: true },
        "column_left" => Op::MoveColumns { right: false },
        "column_right" => Op::MoveColumns { right: true },
        "align_left" => Op::Align(Align::Left),
        "align_center" => Op::Align(Align::Center),
        "align_right" => Op::Align(Align::Right),
        "merge" => Op::Merge,
        "split" => Op::Split,
        "delete_table" => Op::DeleteTable,
        _ => return None,
    })
}

/// The edit `op` is, or why it can't be done, as the status bar says it.
/// `names` are the columns a file's table draws.
pub fn apply(st: &State, op: Op, names: Option<&[String]>) -> Result<Edit, &'static str> {
    let (span, table) = table_at(st, st.selection().head).ok_or(NO_TABLE)?;
    if op == Op::DeleteTable {
        return Ok(crate::edit::replace(st, span.clone(), ""));
    }
    match &table.content {
        TableContent::Rows(grid) => in_rows(st, span, table, grid, op),
        TableContent::File(file) => in_file(st, span, table, file, op, names),
    }
}

/// Whether something is wrong with the table's own source: not with the
/// text of a cell or of its caption, which no operation reads.
fn has_errors(st: &State, span: &Span, table: &Table) -> bool {
    let within = |inner: &Span, outer: &Span| outer.start <= inner.start && inner.end <= outer.end;
    let grid = table.grid();
    let of_text = |at: &Span| {
        table.caption.as_ref().map(Caption::span).is_some_and(|c| within(at, c))
            || grid.is_some_and(|g| g.cells().any(|c| within(at, &c.extent)))
    };
    let analysis = st.analysis();
    let mut errors = analysis.diagnostics().iter().filter(|d| d.severity == rinc::Severity::Error);
    // One left open in a cell has taken what follows it, and a `<` or `^`
    // with nothing to join is text.
    let mut open = analysis.scopes().iter().filter(|s| {
        use ScopeKind::*;
        within(&s.open, span) && matches!(s.kind, Table | BlockArguments | Row | Code | Math | Citation | Reference)
    });
    let alone = |c: &rinc::ast::Cell| c.place == CellPlace::ONE && matches!(&st.text()[c.span.clone()], "<" | "^");
    errors.any(|d| within(&d.span, span) && !of_text(&d.span))
        || open.any(|s| s.is_unclosed())
        || grid.is_some_and(|g| g.cells().any(alone))
}

/// A table's cells as an operation leaves them.
struct Layout {
    /// Which each row and column was; `None` for a new one.
    rows: Vec<Option<usize>>,
    columns: Vec<Option<usize>>,
    /// By their places before: the first of the cell each is in, and the
    /// text of those that are first.
    own: Vec<Vec<Slot>>,
    texts: Vec<Vec<String>>,
}

impl Layout {
    fn of(st: &State, grid: &Grid, shape: &Shape) -> Layout {
        let columns = 0..grid.columns;
        let own = |row| columns.clone().map(|column| shape.own(Slot { row, column })).collect();
        let texts = |row: &rinc::ast::GridRow| row.cells.iter().map(|c| st.text()[c.span.clone()].to_owned()).collect();
        Layout {
            rows: (0..grid.rows.len()).map(Some).collect(),
            columns: columns.clone().map(Some).collect(),
            own: (0..grid.rows.len()).map(own).collect(),
            texts: grid.rows.iter().map(texts).collect(),
        }
    }

    /// The first place, before, of the cell now at each place; `None` for a
    /// new one. A new row or column inside a cell is of that cell.
    fn cells(&self) -> Vec<Vec<Option<Slot>>> {
        let own = |r: Option<usize>, c: Option<usize>| Some(self.own[r?][c?]);
        let around =
            |of: &[Option<usize>], i: usize| (i.checked_sub(1).and_then(|b| of[b]), of.get(i + 1).copied().flatten());
        let cell = |i: usize, j: usize| {
            let (row, column) = (self.rows[i], self.columns[j]);
            let (before, after) = if row.is_none() {
                let (above, below) = around(&self.rows, i);
                (own(above, column), own(below, column))
            } else if column.is_none() {
                let (left, right) = around(&self.columns, j);
                (own(row, left), own(row, right))
            } else {
                return own(row, column);
            };
            before.filter(|_| before == after)
        };
        (0..self.rows.len()).map(|i| (0..self.columns.len()).map(|j| cell(i, j)).collect()).collect()
    }
}

/// Where each cell first is among `cells`.
fn firsts(cells: &[Vec<Option<Slot>>]) -> HashMap<Slot, Slot> {
    let mut out = HashMap::new();
    for (row, of) in cells.iter().enumerate() {
        for (column, cell) in of.iter().enumerate() {
            if let Some(cell) = cell {
                out.entry(*cell).or_insert(Slot { row, column });
            }
        }
    }
    out
}

/// What an operation makes of a table's rows.
struct Plan {
    new: Layout,
    /// What it changes but for the cells.
    edits: Vec<Replace>,
    /// Whether a new row is of the header, and the column a new one aligns as.
    header: bool,
    like: Option<usize>,
}

/// What `op` makes of the table with the cells of `rect` selected.
fn planned(
    st: &State,
    span: &Span,
    table: &Table,
    grid: &Grid,
    shape: &Shape,
    rect: &Rect,
    op: Op,
) -> Result<Plan, &'static str> {
    let mut new = Layout::of(st, grid, shape);
    let mut edits = Vec::new();
    let (mut header, mut like) = (false, None);
    let everywhere = |rect: &Rect| {
        let columns = rect.columns.clone();
        rect.rows.clone().flat_map(move |row| columns.clone().map(move |column| Slot { row, column }))
    };
    match op {
        Op::InsertRow { below } => {
            let (at, beside) =
                if below { (rect.rows.end, rect.rows.end - 1) } else { (rect.rows.start, rect.rows.start) };
            header = beside < grid.headers;
            new.rows.insert(at, None);
        }
        Op::AppendRow => new.rows.push(None),
        Op::InsertColumn { after } => {
            let (at, beside) =
                if after { (rect.columns.end, rect.columns.end - 1) } else { (rect.columns.start, rect.columns.start) };
            like = Some(beside);
            new.columns.insert(at, None);
        }
        Op::AppendColumn => {
            like = Some(grid.columns - 1);
            new.columns.push(None);
        }
        Op::DeleteRows if rect.rows.start == 0 && rect.rows.end >= grid.headers => return Err(LAST_HEADER),
        Op::DeleteRows => drop(new.rows.drain(rect.rows.clone())),
        Op::DeleteColumns if rect.columns == (0..grid.columns) => return Err(LAST_COLUMN),
        Op::DeleteColumns => drop(new.columns.drain(rect.columns.clone())),
        Op::MoveRows { .. } | Op::PlaceRows { .. } => {
            if let Some((a, b)) = swapped(shape, Axis::Rows, &rect.rows, op)? {
                let lines = |r: &Range<usize>| grid.rows[r.start].span.start..grid.rows[r.end - 1].span.end;
                edits.push(Replace { range: lines(&a), text: st.text()[lines(&b)].to_owned() });
                edits.push(Replace { range: lines(&b), text: st.text()[lines(&a)].to_owned() });
                new.rows = after_swap(grid.rows.len(), &a, &b);
            }
        }
        Op::MoveColumns { .. } | Op::PlaceColumns { .. } => {
            if let Some((a, b)) = swapped(shape, Axis::Columns, &rect.columns, op)? {
                new.columns = after_swap(grid.columns, &a, &b);
            }
        }
        Op::Align(align) => edits.extend(align_columns(st, span, table, &table.aligns, &rect.columns, align)),
        Op::Merge => {
            let to = Slot { row: rect.rows.start, column: rect.columns.start };
            if everywhere(rect).all(|s| shape.own(s) == to) {
                return Err(ONE_CELL);
            }
            if rect.rows.contains(&(grid.headers - 1)) && rect.rows.contains(&grid.headers) {
                return Err(SECTIONS);
            }
            let first = everywhere(rect).filter(|&s| shape.own(s) == s);
            let texts: Vec<&str> =
                first.map(|s| new.texts[s.row][s.column].as_str()).filter(|t| !t.is_empty()).collect();
            new.texts[to.row][to.column] = text::settled(&text::together(&texts));
            everywhere(rect).for_each(|s| new.own[s.row][s.column] = to);
        }
        Op::Split => {
            if everywhere(rect).all(|s| shape.own(s) == s) {
                return Err(NOT_MERGED);
            }
            for s in everywhere(rect) {
                if shape.own(s) != s {
                    new.texts[s.row][s.column].clear();
                }
                new.own[s.row][s.column] = s;
            }
        }
        Op::Clear => everywhere(rect).filter(|&s| shape.own(s) == s).for_each(|s| new.texts[s.row][s.column].clear()),
        Op::DeleteTable => unreachable!("done for any table"),
    }
    Ok(Plan { new, edits, header, like })
}

fn in_rows(st: &State, span: &Span, table: &Table, grid: &Grid, op: Op) -> Result<Edit, &'static str> {
    if has_errors(st, span, table) {
        return Err(ERRORS);
    }
    let sel = st.selection();
    let caret = cell_at(st, sel.head).map(|(slot, _)| CellSpan { anchor: slot, head: slot });
    let shape = Shape::of(grid);
    let selected = sel.cells.or(caret).ok_or(NO_TABLE)?;
    let rect = shape.rect(selected);
    let Plan { new, mut edits, header, like } = planned(st, span, table, grid, &shape, &rect, op)?;
    let cells = new.cells();
    if !matches!(op, Op::MoveRows { .. } | Op::PlaceRows { .. } | Op::Align(_)) {
        edits.extend(rows(st, grid, &shape, &new, &cells, op, header));
        if let Some(at) = &table.align_span
            && !new.columns.iter().copied().eq((0..grid.columns).map(Some))
        {
            let aligns = new.columns.iter().map(|c| table.aligns[c.or(like).unwrap_or(0)]).collect::<Vec<_>>();
            edits.extend(align_list(st, at, &aligns, &new.columns, op.moves_columns()));
        }
    }
    edits.sort_by_key(|e| (e.range.start, e.range.end));

    // The table as it is then, which says where its cells are.
    let whole = applied(st.text(), &edits);
    let analysis = rinc::analyze(whole[span.start..span.end + whole.len() - st.text().len()].to_owned());
    let block = analysis.document().blocks.first();
    let now =
        block.and_then(|b| if let rinc::ast::BlockKind::Table(t) = &b.kind { t.grid() } else { None }).ok_or(ERRORS)?;
    let same = now.columns == new.columns.len() && now.rows.len() == new.rows.len();
    let now_shape = Shape::of(now);
    let at = |slot: Slot| {
        let own = now_shape.own(slot);
        let cell = &now.rows[own.row].cells[own.column];
        (span.start + cell.span.start, span.start + cell.span.end, span.start + cell.extent.end)
    };
    if !same {
        return Err(ERRORS);
    }
    let kept = |of: &[Option<usize>], i: usize| of.iter().position(|x| *x == Some(i));
    let nearest = |slot: Slot| {
        let place = |of: &[Option<usize>], i: usize| of.iter().flatten().filter(|&&x| x < i).count().min(of.len() - 1);
        Selection::caret(at(Slot { row: place(&new.rows, slot.row), column: place(&new.columns, slot.column) }).1)
    };
    let after = match sel.cells {
        _ if op == Op::AppendRow => Selection::caret(at(Slot { row: new.rows.len() - 1, column: 0 }).0),
        Some(_) if op == Op::Split => {
            let head = Slot { row: rect.rows.end - 1, column: rect.columns.end - 1 };
            let anchor = Slot { row: rect.rows.start, column: rect.columns.start };
            Selection::of_cells(at(anchor).1, CellSpan { anchor, head })
        }
        Some(_) => {
            let CellSpan { anchor, head } = shape.clamp(selected);
            let to = |s: Slot| Some(Slot { row: kept(&new.rows, s.row)?, column: kept(&new.columns, s.column)? });
            match (to(anchor), to(head)) {
                // Of cells merged now, the first is the active one.
                (Some(anchor), Some(head)) => {
                    Selection::of_cells(at(anchor).1, CellSpan { anchor: now_shape.own(anchor), head })
                }
                _ => nearest(anchor),
            }
        }
        None => {
            let slot = selected.anchor;
            let was = &grid.rows[slot.row].cells[slot.column].span;
            match firsts(&cells).get(&slot).copied() {
                Some(place) => {
                    let (start, text_end, end) = at(place);
                    let (old, new) = (&st.text()[was.clone()], &whole[start..text_end]);
                    let to = |pos: usize| (start + text::carried(old, new, pos.saturating_sub(was.start))).min(end);
                    Selection::new(to(sel.anchor), to(sel.head))
                }
                None => nearest(slot),
            }
        }
    };
    edited(st, edits, after)
}

/// The changes to a table's rows that make its cells `cells`: to each row
/// that holds something else then, to those that go, and the new ones.
fn rows(
    st: &State,
    grid: &Grid,
    shape: &Shape,
    new: &Layout,
    cells: &[Vec<Option<Slot>>],
    op: Op,
    header: bool,
) -> Vec<Replace> {
    let text = st.text();
    let line_end = |pos: usize| text[pos..].find('\n').map_or(text.len(), |n| pos + n);
    let moved = op.moves_columns();
    // A cell of as many places as before is written as it was.
    let mut sizes = HashMap::new();
    let places = firsts(cells);
    cells.iter().flatten().flatten().for_each(|c| *sizes.entry(*c).or_insert(0) += 1);
    let as_it_was = |cell: Slot| {
        let Rect { rows, columns } = shape.extent(cell);
        shape.own(cell) == cell && sizes[&cell] == rows.len() * columns.len()
    };
    // Each row's texts, and whether each is a cell's, not a mark.
    let written = |i: usize| -> Vec<(String, bool)> {
        let of = |j: usize| {
            let Some(cell) = cells[i][j] else { return (String::new(), true) };
            let place = places[&cell];
            let (row, column) = (new.rows[i], new.columns[j]);
            if place == (Slot { row: i, column: j }) {
                (new.texts[cell.row][cell.column].clone(), true)
            } else if let (true, Some(r), Some(c)) = (as_it_was(cell), row, column) {
                (new.texts[r][c].clone(), false)
            } else {
                (if place.column == j { "^" } else { "<" }.to_owned(), false)
            }
        };
        (0..cells[i].len()).map(of).collect()
    };
    let mut edits = Vec::new();
    for (i, row) in new.rows.iter().enumerate() {
        let texts = written(i);
        let Some(old) = row.map(|r| &grid.rows[r]) else {
            let texts: Vec<String> = texts.into_iter().map(|(t, _)| t).collect();
            let line = format!(
                "{}{})",
                if header { "@header(" } else { "@row(" },
                joined(&[], &vec![None; texts.len()], &texts, false, ";")
            );
            let beside = |i: Option<usize>| i.and_then(|i| *new.rows.get(i)?).map(|r| grid.rows[r].span.clone());
            edits.push(match beside(if op == (Op::InsertRow { below: false }) { Some(i + 1) } else { None }) {
                Some(below) => Replace { range: below.start..below.start, text: format!("{line}\n") },
                None => {
                    let end = beside(i.checked_sub(1)).map_or(text.len(), |above| line_end(above.end));
                    Replace { range: end..end, text: format!("\n{line}") }
                }
            });
            continue;
        };
        let parts: Vec<Part> = old.cells.iter().map(|c| Part::of(text, &c.extent, &c.span)).collect();
        let same = new.columns.len() == parts.len()
            && !moved
            && new.columns.iter().all(Option::is_some)
            && texts.iter().zip(&parts).all(|((t, _), p)| *t == p.text);
        if same {
            continue;
        }
        // The text of the cell after it is another now.
        let texts: Vec<String> = texts.into_iter().map(|(t, own)| if own { text::bounded(t) } else { t }).collect();
        let all = old.cells[0].extent.start..old.cells[old.cells.len() - 1].extent.end;
        edits.extend(differing(text, all, &joined(&parts, &new.columns, &texts, moved, ";")));
    }
    // Rows that go, with the blank lines between them.
    let gone: Vec<usize> = (0..grid.rows.len()).filter(|&r| !new.rows.contains(&Some(r))).collect();
    if let (Some(&a), Some(&b)) = (gone.first(), gone.last()) {
        let end = (line_end(grid.rows[b].span.end) + 1).min(text.len());
        edits.push(Replace { range: grid.rows[a].span.start..end, text: String::new() });
    }
    edits
}

/// One of a list's entries as it is written.
struct Part<'a> {
    lead: &'a str,
    text: &'a str,
    trail: &'a str,
}

impl<'a> Part<'a> {
    fn of(text: &'a str, extent: &Range<usize>, span: &Range<usize>) -> Part<'a> {
        // The spaces of an empty one are all before where its text would be.
        let start = if span.is_empty() { extent.end } else { span.start };
        let end = start.max(span.end);
        Part { lead: &text[extent.start..start], text: &text[start..end], trail: &text[end..extent.end] }
    }
}

/// A list of `texts`, each `sep` from the next, that were `parts`: `order`
/// says which each was. Each keeps the spaces around it, or with `moved`
/// takes those of where it goes. A new one gets a space after its `sep`.
fn joined(parts: &[Part], order: &[Option<usize>], texts: &[String], moved: bool, sep: &str) -> String {
    let mut out = String::new();
    for (i, (from, text)) in order.iter().zip(texts).enumerate() {
        let after = if i > 0 { " " } else { "" };
        if i > 0 {
            out.push_str(sep);
        }
        let Some(p) = from.map(|from| if moved { i } else { from }) else {
            out.push_str(after);
            out.push_str(text);
            continue;
        };
        let Part { mut lead, text: was, trail } = parts[p];
        if i == 0 && p > 0 {
            lead = parts[0].lead;
        } else if i > 0 && p == 0 && !lead.contains('\n') {
            lead = after;
        }
        let empties = was.is_empty() != text.is_empty();
        if empties && !lead.contains('\n') && !trail.contains('\n') {
            out.extend([after, text]);
        } else if empties {
            out.extend([lead, trail, text]);
        } else {
            out.extend([lead, text, trail]);
        }
    }
    out
}

/// `range` of `text` made `new`, without what is the same at both ends.
fn differing(text: &str, range: Range<usize>, new: &str) -> Option<Replace> {
    let old = &text[range.clone()];
    let same = |a: &mut dyn Iterator<Item = (char, char)>| {
        a.take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum::<usize>()
    };
    let start = same(&mut old.chars().zip(new.chars()));
    let end = same(&mut old[start..].chars().rev().zip(new[start..].chars().rev()));
    let range = range.start + start..range.end - end;
    let text = new[start..new.len() - end].to_owned();
    (!range.is_empty() || !text.is_empty()).then_some(Replace { range, text })
}

/// `text` with `edits`, in order, made.
fn applied(text: &str, edits: &[Replace]) -> String {
    let (mut out, mut at) = (String::with_capacity(text.len()), 0);
    for e in edits {
        out.push_str(&text[at..e.range.start]);
        out.push_str(&e.text);
        at = e.range.end;
    }
    out + &text[at..]
}

fn edited(st: &State, mut edits: Vec<Replace>, after: Selection) -> Result<Edit, &'static str> {
    edits.sort_by_key(|e| (e.range.start, e.range.end));
    let change = Change::at(st, edits, after).map_err(|_| ERRORS)?;
    Ok(Edit { change, kind: EditKind::Other })
}

/// Two runs of rows or columns, side by side.
type Runs = (Range<usize>, Range<usize>);

/// The two runs side by side that trade places as `op`, which moves, moves
/// the rows or columns `touched`; `None` if they are there already.
fn swapped(shape: &Shape, axis: Axis, touched: &Range<usize>, op: Op) -> Result<Option<Runs>, &'static str> {
    let (run, places) = shape.places(axis, touched);
    let to = match op {
        Op::MoveRows { down: true } | Op::MoveColumns { right: true } => places.iter().find(|to| **to > run.end),
        Op::MoveRows { .. } | Op::MoveColumns { .. } => places.iter().rfind(|to| **to < run.start),
        Op::PlaceRows { before } | Op::PlaceColumns { before } => places.iter().find(|to| **to == before),
        _ => None,
    };
    let to = *to.ok_or(EDGE)?;
    Ok(if to > run.end {
        Some((run.clone(), run.end..to))
    } else if to < run.start {
        Some((to..run.start, run))
    } else {
        None
    })
}

/// Which each of `count` was once `a` and `b`, just after it, trade places.
fn after_swap(count: usize, a: &Range<usize>, b: &Range<usize>) -> Vec<Option<usize>> {
    (0..a.start).chain(b.clone()).chain(a.clone()).chain(b.end..count).map(Some).collect()
}

fn word(align: Align) -> &'static str {
    match align {
        Align::Left => "left",
        Align::Center => "center",
        Align::Right => "right",
    }
}

/// `align`'s list, at `at`, made `aligns`, each of which was the one that
/// `order` says.
fn align_list(st: &State, at: &Span, aligns: &[Align], order: &[Option<usize>], moved: bool) -> Option<Replace> {
    let texts: Vec<String> = aligns.iter().map(|a| word(*a).to_owned()).collect();
    let inner = at.start + 1..at.end - 1;
    let mut pos = inner.start;
    let mut extents = st.text()[inner.clone()].split(',').map(|entry| {
        let start = pos;
        pos += entry.len() + 1;
        start..start + entry.len()
    });
    let extents: Vec<Range<usize>> = extents.by_ref().collect();
    list(st, inner, &extents, order, &texts, moved)
}

/// The list in `inner` of `st`'s text, whose entries are at `extents`, made
/// `texts`; written anew if `order` is of others.
fn list(
    st: &State,
    inner: Range<usize>,
    extents: &[Range<usize>],
    order: &[Option<usize>],
    texts: &[String],
    moved: bool,
) -> Option<Replace> {
    let part = |e: &Range<usize>| {
        let entry = &st.text()[e.clone()];
        let start = e.start + entry.len() - entry.trim_start().len();
        Part::of(st.text(), e, &(start..start + entry.trim().len()))
    };
    let parts: Vec<Part> = extents.iter().map(part).collect();
    let known = order.iter().flatten().all(|&c| c < parts.len()) && (!moved || parts.len() == texts.len());
    let whole = known && parts.iter().all(|p| !p.text.is_empty());
    let new = if whole { joined(&parts, order, texts, moved, ",") } else { texts.join(", ") };
    differing(st.text(), inner, &new)
}

/// The table's `align` with `align` for the columns `touched`, `aligns`
/// being each one's now: added if there is none, and gone if every column
/// is `left`.
fn align_columns(
    st: &State,
    span: &Span,
    table: &Table,
    aligns: &[Align],
    touched: &Range<usize>,
    align: Align,
) -> Option<Replace> {
    let mut aligns = aligns.to_vec();
    aligns[touched.clone()].fill(align);
    let all_left = aligns.iter().all(|a| *a == Align::Left);
    let text = st.text();
    let args =
        st.analysis().scopes().iter().find(|s| s.kind == ScopeKind::BlockArguments && s.open.start >= span.start)?;
    let args = args.content.clone();
    let Some(at) = &table.align_span else {
        if all_left {
            return None;
        }
        let words: Vec<&str> = aligns.iter().map(|a| word(*a)).collect();
        let before = text[args.clone()].trim_end();
        let (at, sep) = match before {
            "" => (args.start, ""),
            _ if before.ends_with(',') => (args.start + before.len(), " "),
            _ => (args.start + before.len(), ", "),
        };
        return Some(Replace { range: at..at, text: format!("{sep}align=[{}]", words.join(", ")) });
    };
    if !all_left {
        let order: Vec<Option<usize>> = (0..aligns.len()).map(Some).collect();
        return align_list(st, at, &aligns, &order, false);
    }
    // With the comma before it, or the one after.
    let key = args.start + text[args.start..at.start].rfind("align")?;
    let before = text[args.start..key].trim_end();
    if before.ends_with(',') {
        return Some(Replace { range: args.start + before.len() - 1..at.end, text: String::new() });
    }
    let rest = &text[at.end..args.end];
    let after = rest.trim_start().strip_prefix(',').map_or(rest, str::trim_start);
    Some(Replace { range: key..args.end - after.len(), text: String::new() })
}

fn in_file(
    st: &State,
    span: &Span,
    table: &Table,
    file: &TableFile,
    op: Op,
    names: Option<&[String]>,
) -> Result<Edit, &'static str> {
    use Op::{Align, DeleteColumns, MoveColumns, PlaceColumns};
    if !matches!(op, Align(_) | DeleteColumns | MoveColumns { .. } | PlaceColumns { .. }) {
        return Err(FILE);
    }
    let sel = st.selection();
    let CellSpan { anchor, head } = sel.cells.ok_or(NO_TABLE)?;
    if has_errors(st, span, table) {
        return Err(ERRORS);
    }
    let names = names.filter(|n| !n.is_empty()).ok_or(NAMES)?;
    let count = names.len();
    let touched = anchor.column.min(head.column).min(count - 1)..anchor.column.max(head.column).min(count - 1) + 1;
    let mut aligns = table.aligns.clone();
    aligns.resize(count, Default::default());
    if let Align(align) = op {
        return edited(st, align_columns(st, span, table, &aligns, &touched, align).into_iter().collect(), sel);
    }
    let mut order: Vec<Option<usize>> = (0..count).map(Some).collect();
    if op == DeleteColumns {
        if touched.len() == count {
            return Err(LAST_COLUMN);
        }
        order.drain(touched);
    } else {
        let shape = Shape::of_file(1, count);
        let Some((a, b)) = swapped(&shape, Axis::Columns, &touched, op)? else {
            return edited(st, Vec::new(), sel);
        };
        order = after_swap(count, &a, &b);
    }
    let mut seen = std::collections::HashSet::new();
    if names.iter().any(|n| n.is_empty() || n.contains('\n') || !seen.insert(n)) {
        return Err(NAMES);
    }
    let moved = op.moves_columns();
    let texts: Vec<String> = order.iter().flatten().map(|&c| rinc::args::quoted(&names[c])).collect();
    let mut edits = Vec::new();
    match file.columns.as_deref() {
        Some([one @ .., last]) => {
            let start = one.first().unwrap_or(last).span.start;
            let all: Vec<&Quoted> = one.iter().chain([last]).collect();
            // From the comma before each to the one after.
            let comma =
                |a: &Quoted, b: &Quoted| a.span.end + st.text()[a.span.end..b.span.start].find(',').unwrap_or(0);
            let extents: Vec<Range<usize>> = (0..all.len())
                .map(|i| {
                    let from = if i == 0 { start } else { comma(all[i - 1], all[i]) + 1 };
                    from..all.get(i + 1).map_or(last.span.end, |next| comma(all[i], next))
                })
                .collect();
            edits.extend(list(st, start..last.span.end, &extents, &order, &texts, moved));
        }
        _ => {
            let at = file.path_span.end;
            edits.push(Replace { range: at..at, text: format!(", columns=[{}]", texts.join(", ")) });
        }
    }
    if let Some(at) = &table.align_span {
        let aligns: Vec<_> = order.iter().flatten().map(|&c| aligns[c]).collect();
        edits.extend(align_list(st, at, &aligns, &order, moved));
    }
    let to = |s: Slot| {
        let kept = order.iter().position(|c| *c == Some(s.column));
        let left = order.iter().flatten().filter(|&&c| c < s.column).count();
        Slot { column: kept.unwrap_or(left.min(order.len() - 1)), ..s }
    };
    let cells = CellSpan { anchor: to(anchor), head: to(head) };
    edited(st, edits, Selection::of_cells(sel.head, cells))
}

#[cfg(test)]
mod tests {
    use super::super::random::{self, below};
    use super::super::tests::{T, grid, marked, session, slot, st};
    use super::*;
    use crate::session::Intent;
    use crate::session::Session;

    fn done(s: &mut Session, op: Op) -> Result<(), &'static str> {
        let e = apply(&s.state(), op, None)?;
        s.commit(e.change, e.kind).expect("an operation's edit commits");
        Ok(())
    }

    /// `op` with the caret in the cell marked.
    fn op(before: &str, op: Op) -> String {
        let mut s = session(before);
        done(&mut s, op).unwrap_or_else(|why| panic!("{why}\n{before}"));
        marked(&s.state())
    }

    fn select(s: &mut Session, a: (usize, usize), h: (usize, usize)) {
        let cells = CellSpan { anchor: slot(a.0, a.1), head: slot(h.0, h.1) };
        let at = {
            let st = s.state();
            let active = Shape::of(grid(&st)).own(cells.anchor);
            grid(&st).rows[active.row].cells[active.column].span.end
        };
        s.set_selection(Selection::of_cells(at, cells));
    }

    /// `op` with cells selected: the text, and the cells selected then.
    fn on(before: &str, a: (usize, usize), h: (usize, usize), op: Op) -> (String, Option<[(usize, usize); 2]>) {
        let mut s = session(&format!("‸{before}"));
        select(&mut s, a, h);
        done(&mut s, op).unwrap_or_else(|why| panic!("{why}\n{before}"));
        let st = s.state();
        let cells = st.selection().cells.map(|c| [c.anchor, c.head].map(|s| (s.row, s.column)));
        (st.text().to_owned(), cells)
    }

    fn why(before: &str, op: Op) -> &'static str {
        apply(&st(before), op, None).expect_err("a reason")
    }

    fn table(rows: &str) -> String {
        format!("@table()\n{rows}\n@end(table)")
    }

    const ABOVE: Op = Op::InsertRow { below: false };
    const BELOW: Op = Op::InsertRow { below: true };
    const BEFORE: Op = Op::InsertColumn { after: false };
    const AFTER: Op = Op::InsertColumn { after: true };
    const UP: Op = Op::MoveRows { down: false };
    const DOWN: Op = Op::MoveRows { down: true };
    const LEFT: Op = Op::MoveColumns { right: false };
    const RIGHT: Op = Op::MoveColumns { right: true };

    #[test]
    fn a_row_inserted_is_of_its_neighbours_kind() {
        let t = |rows: &str| table(rows);
        assert_eq!(op(&t("@header(a; b‸)\n@row(1; 2)"), ABOVE), t("@header(; )\n@header(a; b‸)\n@row(1; 2)"));
        assert_eq!(op(&t("@header(a; b‸)\n@row(1; 2)"), BELOW), t("@header(a; b‸)\n@header(; )\n@row(1; 2)"));
        assert_eq!(op(&t("@header(a; b)\n@row(‸1; 2)"), ABOVE), t("@header(a; b)\n@row(; )\n@row(‸1; 2)"));
        assert_eq!(op(&t("@header(a; b)\n@row(‸1; 2)  "), BELOW), t("@header(a; b)\n@row(‸1; 2)  \n@row(; )"));
        assert_eq!(op(&t("@header(‸a; b)"), Op::AppendRow), t("@header(a; b)\n@row(‸; )"));
        assert_eq!(op(&t("@header(‸a)\n@row(1)\n"), Op::AppendRow), t("@header(a)\n@row(1)\n@row(‸)\n"));
    }

    #[test]
    fn inserting_inside_a_merged_cell_makes_it_larger() {
        assert_eq!(
            op(&T.replace('3', "3‸"), BELOW),
            table("@header(a; b; <)\n@row(1; 2; 3‸)\n@row(^; ^; )\n@row(^; ^; 4)")
        );
        let square = "@header(x; y; z)\n@row(a; <; 1‸)\n@row(^; <; 2)";
        assert_eq!(op(&table(square), BELOW), table("@header(x; y; z)\n@row(a; <; 1‸)\n@row(^; <; )\n@row(^; <; 2)"));
        assert_eq!(
            op(&table("@header(x‸; y; z)\n@row(a; <; 1)\n@row(^; <; 2)"), AFTER),
            table("@header(x‸; ; y; z)\n@row(a; <; <; 1)\n@row(^; <; <; 2)")
        );
        // Beside it, it stays as it is.
        assert_eq!(
            op(&table("@header(x; y; z)\n@row(‸a; <; 1)\n@row(^; <; 2)"), BELOW),
            table("@header(x; y; z)\n@row(‸a; <; 1)\n@row(^; <; 2)\n@row(; ; )")
        );
    }

    #[test]
    fn a_column_goes_in_every_row_and_in_align() {
        let t = |args: &str, rows: &str| format!("@table({args})\n{rows}\n@end(table)");
        assert_eq!(
            op(&t("align=[left, right]", "@header(a; b‸)\n@row(1; 2)"), AFTER),
            t("align=[left, right, right]", "@header(a; b‸; )\n@row(1; 2; )")
        );
        assert_eq!(
            op(&t("align=[left, right]", "@header(a; b‸)\n@row(1; 2)"), BEFORE),
            t("align=[left, right, right]", "@header(a; ; b‸)\n@row(1; ; 2)")
        );
        assert_eq!(op(&t("", "@header(‸a; b)\n@row(1; 2)"), BEFORE), t("", "@header(; ‸a; b)\n@row(; 1; 2)"));
        assert_eq!(op(&t("", "@header(‸a; b)\n@row(1; 2)"), Op::AppendColumn), t("", "@header(‸a; b; )\n@row(1; 2; )"));
    }

    #[test]
    fn deleting_makes_a_merged_cell_smaller_and_keeps_its_text() {
        assert_eq!(op(&T.replace('3', "3‸"), Op::DeleteRows), table("@header(a; b; <)\n@row(1; 2; 4‸)"));
        assert_eq!(op(&T.replace('4', "4‸"), Op::DeleteRows), table("@header(a; b; <)\n@row(1; 2; 3‸)"));
        assert_eq!(
            op(&T.replace("@row(1", "@row(1‸"), Op::DeleteRows),
            table("@header(a; b‸; <)").replace("a; b‸", "a‸; b")
        );
        // Its caret goes with its text.
        let long = "@header(x; y)\n@row(ab; 1)\n@row(^; 2)\n@row(^; 3)";
        let mut s = session(&format!("‸{}", table(long)));
        select(&mut s, (1, 1), (1, 1));
        done(&mut s, Op::DeleteRows).unwrap();
        assert_eq!(marked(&s.state()), table("@header(x; y)\n@row(ab; 2‸)\n@row(^; 3)"));
    }

    #[test]
    fn a_merge_whose_first_column_goes_keeps_its_text() {
        let square = table("@header(x; y; z)\n@row(a; <; 1)\n@row(^; <; 2)");
        let (text, cells) = on(&square, (0, 0), (0, 0), Op::DeleteColumns);
        assert_eq!(text, table("@header(y; z)\n@row(a; 1)\n@row(^; 2)"));
        assert_eq!(cells, None);
        assert_eq!(op(&table("@header(x; ‸; z)\n@row(; 1; )"), Op::DeleteColumns), table("@header(x; z‸)\n@row(; )"));
        assert_eq!(op(&table("@header(x‸; y)\n@row(; <)"), Op::DeleteColumns), table("@header(y‸)\n@row()"));
    }

    #[test]
    fn the_header_and_a_column_stay() {
        assert_eq!(why(&T.replace("(a", "(a‸"), Op::DeleteRows), "A table keeps a header row.");
        let mut s = session(&format!("‸{T}"));
        select(&mut s, (1, 0), (1, 2));
        assert_eq!(apply(&s.state(), Op::DeleteColumns, None).unwrap_err(), "A table keeps a column.");
        select(&mut s, (1, 0), (2, 2));
        done(&mut s, Op::DeleteRows).unwrap();
        assert_eq!(s.state().text(), table("@header(a; b; <)"));
    }

    #[test]
    fn a_table_with_errors_is_left_alone() {
        let errors = "Fix the table's errors first: Edit Source shows them.";
        for rows in [
            "@header(a‸; b)\n@row(1)",
            "@header(a‸; b)\n@row(1; 2; 3)",
            "@header(a‸; b)\n@row(1; 2",
            "@header(a‸; b)\n@row(1; $2)",
            "@header(a‸; b)\n@row(1; ^)",
            "@header(a‸; b)\nwords",
        ] {
            assert_eq!(why(&table(rows), BELOW), errors, "{rows}");
        }
        assert_eq!(why("@table()\n@header(a‸)\n@row(1)", BELOW), errors, "no end");
        assert_eq!(why("@table(align=[left])\n@header(a‸; b)\n@end(table)", BELOW), errors);
        // What is wrong with a cell's or the caption's own text isn't the table's.
        for ok in [
            "@table()\n@header(a‸; @ref(none))\n@end(table)",
            "@table(caption=@format(@ref(none)))\n@header(a‸)\n@end(table)",
        ] {
            assert!(apply(&st(ok), BELOW, None).is_ok(), "{ok}");
        }
    }

    #[test]
    fn other_rows_keep_their_layout() {
        let rows = "@header(a ;b)\n\n@row(\n  1;\n  two\n\n  lines\n)\n\n@row( 3 ;4‸ )";
        assert_eq!(op(&table(rows), ABOVE), table(&rows.replace("@row( 3", "@row(; )\n@row( 3")));
        assert_eq!(
            op(&table(rows), AFTER),
            table("@header(a ;b; )\n\n@row(\n  1;\n  two\n\n  lines\n; )\n\n@row( 3 ;4‸ ; )")
        );
        assert_eq!(op(&table(rows), Op::DeleteRows), table("@header(a ;b)\n\n@row(\n  1;\n  two\n\n  lines‸\n)\n"));
        assert_eq!(op(&table(rows), Op::DeleteColumns), table("@header(a )\n\n@row(\n  1)\n\n@row( 3‸ )"));
    }

    #[test]
    fn a_table_in_a_callout_is_edited_in_place() {
        let t = |rows: &str| format!("one\n\n@callout(note)\n{}\n\ntwo\n@end(callout)\n", table(rows));
        assert_eq!(op(&t("@header(a‸)\n@row(1)"), AFTER), t("@header(a‸; )\n@row(1; )"));
        assert_eq!(op(&t("@header(a)\n@row(1‸)"), Op::DeleteRows), t("@header(a‸)"));
        assert_eq!(why("one‸\n\n@table()\n@header(a)\n@end(table)", AFTER), "Put the caret in a table.");
        assert_eq!(why("@table(‸)\n@header(a)\n@end(table)", AFTER), "Put the caret in a table.");
    }

    #[test]
    fn moving_swaps_the_smallest_blocks() {
        let five = "@header(a; b; <)\n@row(1; 2; 3)\n@row(^; ^; 4)\n\n@row(5‸; 6; 7)";
        let up = "@header(a; b; <)\n@row(5‸; 6; 7)\n\n@row(1; 2; 3)\n@row(^; ^; 4)";
        assert_eq!(op(&table(five), UP), table(up));
        assert_eq!(op(&table(up), DOWN), table(five));
        let t = |align: &str, rows: &str| format!("@table(align=[{align}])\n{rows}\n@end(table)");
        let before = t("left, right, center", "@header(a‸ ;b; c)\n@row(1;2 ; <)");
        let after = t("right, center, left", "@header(b ;c; a‸)\n@row(2;< ; 1)");
        assert_eq!(op(&before, RIGHT), after);
        assert_eq!(op(&after, LEFT), before);
        let (text, cells) = on(&table("@header(a; b)\n@row(1; 2)\n@row(3; 4)"), (1, 0), (1, 1), DOWN);
        assert_eq!(text, table("@header(a; b)\n@row(3; 4)\n@row(1; 2)"));
        assert_eq!(cells, Some([(2, 0), (2, 1)]));
        // An empty cell's text goes in as if typed there.
        assert_eq!(op(&table("@header(‸a;)"), RIGHT), table("@header(; ‸a)"));
    }

    const EDGE: &str = "It is at the edge already.";

    #[test]
    fn rows_stay_in_their_section() {
        let t = |rows: &str| table(rows);
        assert_eq!(why(&t("@header(a)\n@header(b‸)\n@row(1)"), DOWN), EDGE);
        assert_eq!(why(&t("@header(a)\n@row(‸1)\n@row(2)"), UP), EDGE);
        assert_eq!(why(&t("@header(a)\n@row(1)\n@row(2‸)"), DOWN), EDGE);
        assert_eq!(why(&t("@header(a‸; b)"), LEFT), EDGE);
        assert_eq!(why(&t("@header(a; b‸)"), RIGHT), EDGE);
        assert_eq!(op(&t("@header(a)\n@header(b‸)"), UP), t("@header(b‸)\n@header(a)"));
    }

    #[test]
    fn a_dragged_run_is_told_where_it_can_go() {
        let st =
            session(&table("@header(a‸; b; <)\n@row(1; 2; 3)\n@row(4; 5; 6)\n@row(^; 7; 8)\n@row(9; 0; 0)")).state();
        let shape = Shape::of(grid(&st));
        assert_eq!(shape.places(Axis::Rows, &(1..2)), (1..2, vec![1, 2, 4, 5]));
        assert_eq!(shape.places(Axis::Rows, &(3..4)), (2..4, vec![1, 2, 4, 5]));
        assert_eq!(shape.places(Axis::Rows, &(0..1)), (0..1, vec![0, 1]));
        // The header doesn't go with rows.
        assert_eq!(shape.places(Axis::Rows, &(0..2)), (0..2, vec![]));
        assert_eq!(shape.places(Axis::Columns, &(2..3)), (1..3, vec![0, 1, 3]));
    }

    #[test]
    fn a_dragged_run_goes_where_it_is_put() {
        let rows = "@header(h; i)\n@row(1; x)\n@row(2; y)\n@row(^; z)\n@row(4‸; w)";
        let place = |before| Op::PlaceRows { before };
        assert_eq!(op(&table(rows), place(1)), table("@header(h; i)\n@row(4‸; w)\n@row(1; x)\n@row(2; y)\n@row(^; z)"));
        assert_eq!(why(&table(rows), place(3)), EDGE, "inside a merged cell");
        assert_eq!(why(&table(rows), place(0)), EDGE, "in the header");
        assert_eq!(why(&table(rows), place(9)), EDGE);
        assert_eq!(op(&table(rows), place(4)), table(rows), "where it is");
        assert_eq!(op(&table(rows), place(5)), table(rows), "where it is");
        let columns = |before| Op::PlaceColumns { before };
        assert_eq!(op(&table("@header(a‸; b; c)"), columns(3)), table("@header(b; c; a‸)"));
        assert_eq!(op(&table("@header(a; b; c‸)"), columns(0)), table("@header(c‸; a; b)"));
    }

    #[test]
    fn aligning_writes_a_word_a_column() {
        let t = |args: &str| format!("@table({args}) {{#t}}\n@header(a; b‸)\n@end(table)");
        let to = |args: &str, align: Align| op(&t(args), Op::Align(align));
        assert_eq!(to("", Align::Right), t("align=[left, right]"));
        assert_eq!(to("align=[left, right]", Align::Left), t(""));
        assert_eq!(to("caption=\"a) b\"", Align::Center), t("caption=\"a) b\", align=[left, center]"));
        assert_eq!(to("caption=\"a\", align=[left, center]", Align::Left), t("caption=\"a\""));
        assert_eq!(to("align=[left, center], caption=\"a\"", Align::Left), t("caption=\"a\""));
        assert_eq!(to("align=[right,  center]", Align::Left), t("align=[right,  left]"));
        assert_eq!(to("\n  caption=\"a\"\n", Align::Right), t("\n  caption=\"a\", align=[left, right]\n"));
        assert_eq!(to("", Align::Left), t(""));
        let (text, _) = on(&table("@header(a; b)"), (0, 0), (0, 1), Op::Align(Align::Center));
        assert_eq!(text, "@table(align=[center, center])\n@header(a; b)\n@end(table)");
    }

    #[test]
    fn merging_keeps_all_the_text() {
        let (text, cells) = on(&table("@header(x; y; z)\n@row(a; b; 1)\n@row(; d; 2)"), (2, 1), (1, 0), Op::Merge);
        assert_eq!(text, table("@header(x; y; z)\n@row(a b d; <; 1)\n@row(^; <; 2)"));
        assert_eq!(cells, Some([(1, 0), (1, 0)]), "the active one is that with the text");
        let (text, _) = on(&table("@header(; b; c)"), (0, 0), (0, 1), Op::Merge);
        assert_eq!(text, table("@header(b; <; c)"));
        let (text, _) = on(&table("@header(\\<; ; c)"), (0, 0), (0, 1), Op::Merge);
        assert_eq!(text, table("@header(\\<; <; c)"));
        // Two that share a formula's `$` only once side by side.
        let (text, _) = on(&table("@header(\\$5; 6\\$)"), (0, 0), (0, 1), Op::Merge);
        assert_eq!(text, table("@header(\\$5 6\\$; <)"));
    }

    #[test]
    fn splitting_keeps_the_text_in_the_first() {
        let merged = "@header(x; y; z)\n@row(a b; <; 1)\n@row(^; <; 2)";
        assert_eq!(
            op(&table(&merged.replace("a b", "a‸ b")), Op::Split),
            table("@header(x; y; z)\n@row(a‸ b; ; 1)\n@row(; ; 2)")
        );
        let (_, cells) = on(&table(merged), (1, 0), (1, 0), Op::Split);
        assert_eq!(cells, Some([(1, 0), (2, 1)]));
    }

    #[test]
    fn clearing_leaves_the_grid() {
        let (text, cells) = on(T, (1, 0), (2, 2), Op::Clear);
        assert_eq!(text, table("@header(a; b; <)\n@row(; ; )\n@row(^; ^; )"));
        assert_eq!(cells, Some([(1, 0), (2, 2)]));
        assert_eq!(on(&table("@header( a ;\n  b\n)"), (0, 0), (0, 1), Op::Clear).0, table("@header(;\n  \n)"));
    }

    #[test]
    fn a_files_columns_move_and_go() {
        let names = ["a", "say \"hi\"", "c\\d"].map(str::to_owned);
        let go = |args: &str, column: usize, op: Op, names: &[String]| {
            let text = format!("x\n\n@table({args})");
            let mut s = session(&format!("‸{text}"));
            let cells = CellSpan { anchor: slot(2, column), head: slot(2, column) };
            s.set_selection(Selection::of_cells(3, cells));
            let e = apply(&s.state(), op, Some(names))?;
            s.commit(e.change, e.kind).unwrap();
            let st = s.state();
            let sel = st.selection();
            assert_eq!(st.analysis().diagnostics(), [], "{}", st.text());
            assert_eq!((sel.head, sel.cells.map(|c| c.anchor.row)), (3, Some(2)));
            let args = st.text().strip_prefix("x\n\n@table(").unwrap().strip_suffix(")").unwrap();
            Ok::<_, &str>((args.to_owned(), sel.cells.unwrap().anchor.column))
        };
        assert_eq!(
            go("\"a.csv\", caption=\"c\"", 0, RIGHT, &names),
            Ok((r#""a.csv", columns=["say \"hi\"", "a", "c\\d"], caption="c""#.to_owned(), 1))
        );
        let two = ["a", "b"].map(str::to_owned);
        let args = "\"a.csv\", align=[left, right], columns=[\"a\",  \"b\"]";
        assert_eq!(
            go(args, 1, LEFT, &two),
            Ok(("\"a.csv\", align=[right, left], columns=[\"b\",  \"a\"]".to_owned(), 0))
        );
        assert_eq!(
            go(args, 1, Op::DeleteColumns, &two),
            Ok(("\"a.csv\", align=[left], columns=[\"a\"]".to_owned(), 0))
        );
        assert_eq!(
            go("\"a.csv\"", 1, Op::Align(Align::Right), &two),
            Ok(("\"a.csv\", align=[left, right]".to_owned(), 1))
        );
        let own = "The file's columns need names of their own to be moved or deleted.";
        for names in [["a", ""], ["a", "a"]] {
            let names = names.map(str::to_owned);
            assert_eq!(go("\"a.csv\"", 0, RIGHT, &names), Err(own));
            assert_eq!(go("\"a.csv\"", 0, Op::DeleteColumns, &names), Err(own));
            assert!(go("\"a.csv\"", 0, Op::Align(Align::Right), &names).is_ok());
        }
        assert_eq!(go("\"a.csv\"", 0, LEFT, &two), Err(EDGE));
        assert_eq!(go("\"a.csv\"", 0, Op::DeleteColumns, &two[..1]), Err("A table keeps a column."));
        for op in [BELOW, AFTER, UP, Op::AppendRow, Op::AppendColumn, Op::Merge, Op::Split, Op::Clear, Op::DeleteRows] {
            assert_eq!(go("\"a.csv\"", 0, op, &two), Err("A CSV file's rows and cells can't be changed here."));
        }
    }

    #[test]
    fn every_reason_is_said() {
        assert_eq!(why(&table("@header(a‸; b)"), Op::Merge), "Select more than one cell to merge.");
        assert_eq!(why(&table("@header(a‸; <)"), Op::Merge), "Select more than one cell to merge.");
        assert_eq!(why(&table("@header(a‸; b)"), Op::Split), "This cell isn't merged.");
        let mut s = session(&format!("‸{T}"));
        select(&mut s, (0, 0), (1, 0));
        let both = "A header and the rows under it can't be merged.";
        assert_eq!(apply(&s.state(), Op::Merge, None).unwrap_err(), both);
        assert_eq!(apply(&s.state(), DOWN, None).unwrap_err(), EDGE);
        assert_eq!(why("a‸", Op::DeleteTable), "Put the caret in a table.");
    }

    #[test]
    fn deleting_a_table_leaves_a_line_for_the_caret() {
        assert_eq!(op(&format!("a\n\n{}\n\nb", T.replace('3', "3‸")), Op::DeleteTable), "a\n\n‸\n\nb");
    }

    #[test]
    fn the_menus_actions_have_an_operation() {
        let own: Vec<&str> = ACTIONS.iter().map(|(id, _)| *id).filter(|id| action(id).is_none()).collect();
        assert_eq!(own, ["source", "select_row", "select_column", "select_table"]);
        assert_eq!(action("align_center"), Some(Op::Align(Align::Center)));
    }

    /// Each place's cell: the text of the one it is in, and which that is.
    fn view(st: &State) -> Vec<Vec<(Slot, String)>> {
        let g = grid(st);
        let shape = Shape::of(g);
        let cell = |row: usize, column: usize| {
            let own = shape.own(Slot { row, column });
            (own, st.text()[g.rows[own.row].cells[own.column].span.clone()].to_owned())
        };
        (0..g.rows.len()).map(|r| (0..g.columns).map(|c| cell(r, c)).collect()).collect()
    }

    /// The texts of the cells drawn, but for the empty ones, sorted.
    fn texts(st: &State) -> Vec<String> {
        let g = grid(st);
        let own = g.cells().filter(|c| matches!(c.place, CellPlace::Own { .. }));
        let mut texts: Vec<String> =
            own.map(|c| st.text()[c.span.clone()].to_owned()).filter(|t| !t.is_empty()).collect();
        texts.sort();
        texts
    }

    fn aligns(st: &State) -> Vec<Align> {
        table_at(st, 0).unwrap().1.aligns.clone()
    }

    #[test]
    fn the_caret_stays_by_its_character_when_a_cell_is_escaped() {
        let before = "@table()\n@header([x](u \"é‸); z)\n@end(table)";
        assert_eq!(op(before, RIGHT), "@table()\n@header(z; [x]\\(u \"é‸\\))\n@end(table)");
    }

    #[test]
    fn merged_cells_keep_what_they_showed() {
        let merged = |a: &str, b: &str| on(&table(&format!("@header({a}; {b})")), (0, 0), (0, 1), Op::Merge).0;
        assert_eq!(merged("*a", "b*"), table("@header(\\*a b\\*; <)"));
        assert_eq!(merged("*a*", "b"), table("@header(*a* b; <)"));
        assert_eq!(merged("{red}a", "b{/}"), table("@header(\\{red\\}a b\\{/\\}; <)"));
        assert_eq!(merged("{red}a{/}", "b"), table("@header({red}a{/} b; <)"));
    }

    /// One of the operations, for a table of so many rows and columns.
    fn any_op(seed: &mut u64, rows: usize, columns: usize) -> Op {
        let ops = [
            ABOVE,
            BELOW,
            BEFORE,
            AFTER,
            Op::AppendRow,
            Op::AppendColumn,
            Op::DeleteRows,
            Op::DeleteColumns,
            UP,
            DOWN,
            LEFT,
            RIGHT,
            Op::Align(Align::Left),
            Op::Align(Align::Right),
            Op::Merge,
            Op::Split,
            Op::Clear,
            Op::PlaceRows { before: below(seed, rows + 1) },
            Op::PlaceColumns { before: below(seed, columns + 1) },
        ];
        ops[below(seed, ops.len())]
    }

    /// What `op` made of the table's texts: it lost none it shouldn't.
    fn holds(op: Op, before: &State, after: &State, log: &str) {
        match op {
            Op::DeleteRows | Op::DeleteColumns | Op::Clear => {
                let mut left = texts(before);
                for text in texts(after) {
                    let at = left.iter().position(|t| *t == text).unwrap_or_else(|| panic!("{text}\n{log}"));
                    left.remove(at);
                }
            }
            Op::Merge => {
                let words = |st: &State| {
                    let mut words: Vec<String> = texts(st).join(" ").split(' ').map(str::to_owned).collect();
                    words.sort();
                    words
                };
                assert_eq!(words(after), words(before), "{log}");
            }
            _ => assert_eq!(texts(after), texts(before), "{log}"),
        }
        if let Op::MoveColumns { .. } | Op::PlaceColumns { .. } = op {
            // Each column still has its cells and its alignment.
            let columns = |st: &State| {
                let (view, aligns) = (view(st), aligns(st));
                let column = |c: usize| {
                    let texts: Vec<String> = view.iter().map(|row| row[c].1.clone()).collect();
                    format!("{texts:?} {:?}", aligns[c])
                };
                let mut all: Vec<String> = (0..aligns.len()).map(column).collect();
                all.sort();
                all
            };
            assert_eq!(columns(after), columns(before), "{log}");
        }
    }

    #[test]
    fn any_operation_on_any_table_holds() {
        let mut seed = 23;
        for _ in 0..5_000 {
            let mut s = session(&random::table(&mut seed));
            for _ in 0..6 {
                let st = s.state();
                let (rows, columns) = (grid(&st).rows.len(), grid(&st).columns);
                let a = (below(&mut seed, rows), below(&mut seed, columns));
                if below(&mut seed, 2) == 0 {
                    select(&mut s, a, (below(&mut seed, rows), below(&mut seed, columns)));
                } else {
                    let own = Shape::of(grid(&st)).own(slot(a.0, a.1));
                    s.set_selection(Selection::caret(grid(&st).rows[own.row].cells[own.column].span.start));
                }
                let op = any_op(&mut seed, rows, columns);
                let before = s.state();
                if done(&mut s, op).is_err() {
                    assert_eq!((s.state().text(), s.state().selection()), (before.text(), before.selection()));
                    continue;
                }
                let after = s.state();
                let log = format!("{op:?} at {:?}\n{}\n->\n{}", before.selection(), before.text(), after.text());
                assert_eq!(after.analysis().diagnostics(), [], "{log}");
                assert_eq!(table_at(&after, 0).unwrap().0, &(0..after.text().len()), "{log}");
                if let Some(cells) = after.selection().cells {
                    assert_eq!(Shape::of(grid(&after)).own(cells.anchor), cells.anchor, "{log}");
                } else {
                    assert!(cell_at(&after, after.selection().head).is_some(), "{log}");
                }
                holds(op, &before, &after, &log);
                let back = match op {
                    Op::MoveRows { down } => Some(Op::MoveRows { down: !down }),
                    Op::MoveColumns { right } => Some(Op::MoveColumns { right: !right }),
                    _ => None,
                };
                if after.text() == before.text() {
                    continue;
                }
                s.undo();
                assert_eq!((s.state().text(), s.state().selection()), (before.text(), before.selection()), "{log}");
                s.redo();
                assert_eq!((s.state().text(), s.state().selection()), (after.text(), after.selection()), "{log}");
                if let Some(back) = back {
                    let e = apply(&after, back, None).unwrap_or_else(|why| panic!("{why}\n{log}"));
                    let mut again = session(after.text());
                    again.set_selection(after.selection());
                    let e = Edit {
                        change: Change::between(
                            &again.state(),
                            &applied(after.text(), e.change.edits()),
                            Intent::Keeping,
                        ),
                        kind: e.kind,
                    };
                    again.commit(e.change, e.kind).unwrap();
                    assert_eq!(view(&again.state()), view(&before), "{log}");
                    if let Op::MoveRows { .. } = back {
                        assert_eq!(again.state().text(), before.text(), "{log}");
                    }
                }
            }
        }
    }
}
