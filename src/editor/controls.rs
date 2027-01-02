//! What the controls over a drawn table are laid by, and what they do. The
//! controls are `table_controls.rs`.

use std::ops::Range;
use std::rc::Rc;

use rinee_core::session::{Selection, Slot};
use rinee_core::table_edit::ops::Op;
use rinee_core::table_edit::{self, Axis};
use wasm_bindgen::JsCast;
use web_sys::{Element, NodeList};

use super::Editor;

/// How near a table the pointer is still at it: over its controls, or past
/// its edge with something dragged.
const NEAR: f64 = 32.0;

/// A box on the page, from the window's top left corner.
#[derive(Clone, Debug, PartialEq)]
pub struct Edges {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

impl Edges {
    fn of(el: &Element) -> Edges {
        let r = el.get_bounding_client_rect();
        Edges { left: r.left(), top: r.top(), right: r.right(), bottom: r.bottom() }
    }

    /// The same box, from a corner at `x` and `y`.
    pub fn from(&self, x: f64, y: f64) -> Edges {
        Edges { left: self.left - x, top: self.top - y, right: self.right - x, bottom: self.bottom - y }
    }

    fn is_near(&self, (x, y): (f64, f64)) -> bool {
        self.left - NEAR <= x && x <= self.right + NEAR && self.top - NEAR <= y && y <= self.bottom + NEAR
    }
}

/// Where a table's controls go.
#[derive(Clone, Debug, PartialEq)]
pub struct Controls {
    /// Where the table starts in the source.
    pub start: usize,
    /// What shows of it: a wide one scrolls.
    pub table: Edges,
    /// The row, and the column, with a handle, and where they are.
    pub row: Option<(usize, Edges)>,
    pub column: Option<(usize, Edges)>,
    /// Whether its rows are a file's, and none can be added.
    pub rows_fixed: bool,
}

impl Controls {
    /// The same places, from a corner at `x` and `y`.
    pub fn from(self, x: f64, y: f64) -> Controls {
        let place = |at: Option<(usize, Edges)>| at.map(|(i, edges)| (i, edges.from(x, y)));
        Controls { table: self.table.from(x, y), row: place(self.row), column: place(self.column), ..self }
    }
}

/// A table drawn, measured on the page.
struct Measured {
    el: Element,
    shows: Edges,
    rows: NodeList,
}

impl Measured {
    fn of(el: Element) -> Option<Measured> {
        let (table, scroll) = (el.query_selector("table").ok()??, el.query_selector(".scroll").ok()??);
        let (table, scroll) = (Edges::of(&table), Edges::of(&scroll));
        let shows = Edges { left: table.left.max(scroll.left), right: table.right.min(scroll.right), ..table };
        let rows = el.query_selector_all("tr").ok()?;
        Some(Measured { el, shows, rows })
    }

    fn row(&self, i: usize) -> Option<Edges> {
        let row = Edges::of(self.rows.get(u32::try_from(i).ok()?)?.dyn_ref()?);
        Some(Edges { top: row.top, bottom: row.bottom, ..self.shows })
    }

    /// The row at `y`, or the nearest.
    fn row_at(&self, y: f64) -> Option<usize> {
        let (mut from, mut to) = (0, self.rows.length() as usize);
        let last = to.checked_sub(1)?;
        while from < to {
            let i = (from + to) / 2;
            if self.row(i)?.bottom < y { from = i + 1 } else { to = i }
        }
        Some(from.min(last))
    }

    /// The column `i`, all of it: by a cell of its own, if it has one.
    fn column(&self, shape: &table_edit::Shape, i: usize) -> Option<Edges> {
        let slot = |row| Slot { row, column: i };
        let row = (0..shape.rows).find(|row| shape.extent(slot(*row)).columns.len() == 1).unwrap_or(0);
        let Slot { row, column } = shape.own(slot(row));
        let cell = Edges::of(&self.el.query_selector(&format!("[data-cell='{row},{column}']")).ok()??);
        Some(Edges { left: cell.left, right: cell.right, ..self.shows })
    }

    fn column_at(&self, shape: &table_edit::Shape, x: f64) -> Option<usize> {
        (0..shape.columns).find(|i| self.column(shape, *i).is_some_and(|c| c.left <= x && x <= c.right))
    }

    /// `column`, as much of it as shows.
    fn shown(&self, column: Edges) -> Option<Edges> {
        let shows =
            Edges { left: column.left.max(self.shows.left), right: column.right.min(self.shows.right), ..column };
        (shows.left < shows.right).then_some(shows)
    }
}

impl Editor {
    /// `f` is told that what is drawn or selected may have changed. Called
    /// while the editor is borrowed: it must not touch it.
    pub fn set_drawn_listener(&mut self, f: Rc<dyn Fn()>) {
        self.on_drawn = Some(f);
    }

    /// Where the controls go: at the table, row and column of the `pointer`,
    /// or else the caret's. The pointer is still at the table starting at
    /// `last`, which had them, when over them. None show while text is
    /// composed or selected by the pointer.
    pub fn table_controls(&self, pointer: Option<(f64, f64)>, last: Option<usize>) -> Option<Controls> {
        if self.composing.is_some() || self.pointer_down {
            return None;
        }
        let st = self.state();
        let pointed = pointer.and_then(|at| Some((self.pointed_table(at, last)?, at)));
        let start = match &pointed {
            Some((start, _)) => *start,
            None => self.table_start().filter(|_| self.has_focus())?,
        };
        let (shape, at) = (self.shape_at(&st, start)?, Measured::of(self.drawn_at(start)?)?);
        let (row, column) = match pointed {
            Some((_, (x, y))) => {
                (at.row_at(y).filter(|_| y >= at.shows.top && y <= at.shows.bottom), at.column_at(&shape, x))
            }
            None => self.active().map(|slot| (slot.row, slot.column)).unzip(),
        };
        Some(Controls {
            start,
            row: row.and_then(|i| Some((i, at.row(i)?))),
            column: column.and_then(|i| Some((i, at.shown(at.column(&shape, i)?)?))),
            table: at.shows,
            rows_fixed: table_edit::table_at(&st, start)?.1.grid().is_none(),
        })
    }

    /// Where the drawn table starts that the pointer is over, or near if it
    /// is the one starting at `last`.
    fn pointed_table(&self, at: (f64, f64), last: Option<usize>) -> Option<usize> {
        let over = self.root.owner_document()?.element_from_point(at.0 as f32, at.1 as f32)?;
        if self.root.contains(Some(&over))
            && let Some(table) = over.closest("[data-ts]").ok()?
        {
            return self.with_map(|map| map.element_range(&table)).map(|(start, _)| start);
        }
        last.filter(|start| self.drawn_at(*start).and_then(Measured::of).is_some_and(|t| t.shows.is_near(at)))
    }

    /// Makes the table starting at `start` the caret's.
    fn go_to_table(&mut self, start: usize) {
        self.sync_selection();
        if self.table_start() != Some(start) || !self.in_table() {
            let st = self.state();
            self.set_selection(Selection::caret(self.place_in(&st, start).unwrap_or(start)));
        }
    }

    /// Selects a row or column of the table starting at `table`, or with
    /// `extend` up to it from the selection there.
    pub fn select_at(&mut self, table: usize, axis: Axis, index: usize, extend: bool) {
        let here = self.table_start() == Some(table);
        self.go_to_table(table);
        let from = self.active().filter(|_| extend && here);
        let from = from.map_or(index, |slot| if axis == Axis::Rows { slot.row } else { slot.column });
        self.select_run(axis, from, index);
        self.focus();
    }

    /// The rows or columns selected, all of each, in the table starting at
    /// `table`, if `index` is one of them.
    fn whole_run(&self, table: usize, axis: Axis, index: usize) -> Option<Range<usize>> {
        let st = self.state();
        st.selection().cells.filter(|_| self.table_start() == Some(table))?;
        let (shape, rect) = (self.shape(&st)?, self.selected(&st)?);
        let (run, all) = match axis {
            Axis::Rows => (rect.rows, rect.columns == (0..shape.columns)),
            Axis::Columns => (rect.columns, rect.rows == (0..shape.rows)),
        };
        (all && run.contains(&index)).then_some(run)
    }

    /// The table menu's actions for the row or column of a handle, which is
    /// selected, or stays so with others.
    pub fn handle_menu(&mut self, table: usize, axis: Axis, index: usize) -> Vec<(&'static str, bool)> {
        self.sync_selection();
        if self.whole_run(table, axis, index).is_none() {
            self.select_at(table, axis, index, false);
        }
        self.table_items()
    }

    /// Does `op` to the table starting at `table`.
    pub fn command_at(&mut self, table: usize, op: Op) {
        self.go_to_table(table);
        self.command(op);
        self.focus();
    }

    /// Shows the source of the table starting at `table`.
    pub fn source_at(&mut self, table: usize) {
        self.go_to_table(table);
        if let Err(why) = self.toggle_source() {
            self.say(why);
        }
        self.focus();
    }

    /// Selects all that moves with a row or column dragged, with the others
    /// selected if it is one of them. False if it can't move, once said why.
    pub fn lift(&mut self, table: usize, axis: Axis, index: usize) -> bool {
        self.go_to_table(table);
        let st = self.state();
        let places = |touched: &Range<usize>| self.shape(&st).map(|shape| shape.places(axis, touched));
        let all = self.whole_run(table, axis, index).and_then(|run| places(&run)).filter(|(_, to)| !to.is_empty());
        let Some((run, _)) = all.or_else(|| places(&(index..index + 1))) else { return false };
        self.select_run(axis, run.start, run.end - 1);
        self.focus();
        self.lifted = Some((st.version(), self.state().selection()));
        let stay = place_op(axis, run.start);
        self.done(stay).map_err(|why| self.say(why)).is_ok()
    }

    /// Where what was [`lift`](Self::lift)ed goes if it is let go at a point
    /// of the window, and the line that shows it; `None` away from the table,
    /// or if a key or a command has changed or selected something else since.
    pub fn drop_at(&self, axis: Axis, x: f64, y: f64) -> Option<(usize, Edges)> {
        let st = self.state();
        if self.lifted != Some((st.version(), st.selection())) {
            return None;
        }
        let (shape, rect) = (self.shape(&st)?, self.selected(&st)?);
        let at = Measured::of(self.drawn_at(self.table_start()?)?)?;
        if !at.shows.is_near((x, y)) {
            return None;
        }
        let (touched, count) = match axis {
            Axis::Rows => (rect.rows, shape.rows),
            Axis::Columns => (rect.columns, shape.columns),
        };
        let border = |place: usize| {
            let edges = |i| if axis == Axis::Rows { at.row(i) } else { at.column(&shape, i) };
            let (before, after) = (edges(place.min(count - 1))?, place == count);
            Some(match (axis, after) {
                (Axis::Rows, false) => before.top,
                (Axis::Rows, true) => before.bottom,
                (Axis::Columns, false) => before.left,
                (Axis::Columns, true) => before.right,
            })
        };
        let pointer = if axis == Axis::Rows { y } else { x };
        let places = shape.places(axis, &touched).1.into_iter().filter_map(|place| Some((place, border(place)?)));
        let (place, line) = places.min_by(|a, b| (a.1 - pointer).abs().total_cmp(&(b.1 - pointer).abs()))?;
        let edges = match axis {
            Axis::Rows => Edges { top: line - 1.5, bottom: line + 1.5, ..at.shows },
            Axis::Columns => Edges { left: line - 1.5, right: line + 1.5, ..at.shows },
        };
        Some((place, edges))
    }

    /// Moves what was [`lift`](Self::lift)ed to before the row or column
    /// `before`, or after the last; nothing if it is there.
    pub fn place(&mut self, axis: Axis, before: usize) {
        let st = self.state();
        let Some(rect) = self.selected(&st) else { return };
        let run = if axis == Axis::Rows { rect.rows } else { rect.columns };
        if before < run.start || run.end < before {
            self.command(place_op(axis, before));
        }
    }
}

fn place_op(axis: Axis, before: usize) -> Op {
    match axis {
        Axis::Rows => Op::PlaceRows { before },
        Axis::Columns => Op::PlaceColumns { before },
    }
}
