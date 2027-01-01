//! Editing a table where it is drawn: the selection, keys and input in its
//! cells. What they do to the source is `rinee_core::table_edit`'s.

use std::ops::Range;

use rinee_core::drawings::{Drawing, Need};
use rinee_core::edit;
use rinee_core::rinc::ast::{BlockKind, Span};
use rinee_core::session::{CellSpan, Edit, EditKind, Selection, Slot, State};
use rinee_core::table_edit::ops::{self, Op};
use rinee_core::table_edit::{self, Axis, Came, Dir, Left, Rect, Shape, text};
use wasm_bindgen::JsCast;
use web_sys::{Element, KeyboardEvent, MouseEvent, Node};

use super::{ChartPage, Editor, PressedCell, dom_selection};
use crate::dom;

const NOT_DRAWN: &str = "This table has no cells to draw.";
pub(super) const NOT_YET_DRAWN: &str = "The table is still being drawn. Copy again in a moment.";

/// What was drawn of a file's table, and which table it was.
pub(super) struct FileDrawing {
    start: usize,
    path: String,
    /// Whether its source named its columns.
    named: bool,
    drawing: Drawing,
}

/// A table drawn from a file.
struct FileTable {
    /// The header's among them.
    rows: usize,
    /// The names of those drawn.
    columns: Vec<String>,
}

/// Where the text of the cell `slot` is, of the table whose source `pos` is
/// in.
fn cell_text(st: &State, pos: usize, slot: Slot) -> Option<Span> {
    let grid = table_edit::table_at(st, pos)?.1.grid()?;
    Some(grid.rows.get(slot.row)?.cells.get(slot.column)?.span.clone())
}

fn single(slot: Slot) -> CellSpan {
    CellSpan { anchor: slot, head: slot }
}

impl Editor {
    /// The cells selected, if any are.
    pub(super) fn cells(&self) -> Option<CellSpan> {
        self.state().selection().cells
    }

    /// Whether the selection is in a drawn table's cell, or of cells: what
    /// changes lines does nothing there.
    pub(super) fn in_table(&self) -> bool {
        self.cells().is_some() || self.cell().is_some()
    }

    /// The cell of a drawn table that the caret is in, or all the text
    /// selected; the active one, with cells selected.
    pub(super) fn cell(&self) -> Option<Slot> {
        let st = self.state();
        let sel = st.selection().range();
        let (slot, cell) = table_edit::cell_at(&st, sel.start)?;
        (sel.end <= cell.extent.end && self.drawn_table(&st, sel.start).is_some()).then_some(slot)
    }

    /// The cell the caret is in, or the active one of those selected.
    pub(super) fn active(&self) -> Option<Slot> {
        self.cells().map(|c| c.anchor).or_else(|| self.cell())
    }

    /// The table `pos` is in as its file has it, if that is drawn when its
    /// source isn't shown.
    fn file_table(&self, st: &State, pos: usize) -> Option<FileTable> {
        let (span, table) = table_edit::table_at(st, pos)?;
        let file = table.file()?;
        let drawing = self.drawings.shown(&self.need_at(pos)?)?;
        drawing.html.as_ref()?;
        let within = |d: &rinee_core::Diagnostic| span.start <= d.span.start && d.span.end <= span.end;
        if self.all_diagnostics().iter().any(|d| d.is_error() && within(d)) {
            return None;
        }
        // Its source, if it names them, is newer than a drawing that stands
        // in for one on its way.
        let names = file.columns.as_ref().map(|c| c.iter().map(|name| name.value.clone()).collect());
        let rows = drawing.cost.cells.checked_div(drawing.columns.len())?;
        Some(FileTable { rows, columns: names.unwrap_or_else(|| drawing.columns.clone()) })
    }

    /// `op` done to what is selected of the caret's table, or why it can't.
    pub(super) fn done(&self, op: Op) -> Result<Edit, &'static str> {
        let st = self.state();
        let file = self.file_table(&st, st.selection().head);
        ops::apply(&st, op, file.as_ref().map(|f| f.columns.as_slice()))
    }

    /// After an arrow took the caret from `was` past a file's table, which
    /// has no text for it: selects the cell of it that is nearest.
    pub(super) fn stop_at_file(&mut self, was: Selection) {
        let st = self.state();
        let now = st.selection();
        if !now.is_empty() || now.cells.is_some() || was.cells.is_some() {
            return;
        }
        let (from, to) = (was.head.min(now.head), was.head.max(now.head));
        let mut tables = Vec::new();
        rinee_core::rinc::ast::each_block(&st.analysis().document().blocks, &mut |b| {
            let file = matches!(&b.kind, BlockKind::Table(t) if t.file().is_some());
            if file && from <= b.span.start && b.span.end <= to {
                tables.push(b.span.clone());
            }
        });
        let on = now.head > was.head;
        let at = if on { tables.first().map(|s| s.start) } else { tables.last().map(|s| s.end) };
        if let Some(at) = at.filter(|at| self.file_table(&st, *at).is_some()) {
            self.set_selection(Selection::caret(at));
        }
    }

    /// Keeps the cells selected of a file's table as it is now: those there
    /// still are, or the caret at its source if it isn't drawn any more. And
    /// selects its first one once it is, in a document just loaded.
    pub(super) fn settle_cells(&mut self) {
        let st = self.state();
        let sel = st.selection();
        let Some((span, table)) = table_edit::table_at(&st, sel.head) else { return };
        if table.file().is_none() {
            return;
        }
        match (sel.cells, self.shape(&st)) {
            (Some(cells), Some(shape)) if shape.clamp(cells) != cells => {
                self.set_selection(Selection::of_cells(sel.head, shape.clamp(cells)));
            }
            (Some(_), None) => self.reveal(Selection::caret(span.start)),
            (None, Some(_)) if self.just_loaded && sel.is_empty() => {
                self.open = None;
                self.set_selection(sel);
            }
            _ => {}
        }
    }

    /// Where the caret goes in the table `pos` is in, drawn: its nearest
    /// cell, or a file's table's start, which selects its first.
    pub(super) fn place_in(&self, st: &State, pos: usize) -> Option<usize> {
        let file = || self.file_table(st, pos).and_then(|_| Some(table_edit::table_at(st, pos)?.0.start));
        table_edit::nearest_cell(st, pos).or_else(file)
    }

    /// Where the table `pos` is in is, if it is drawn.
    fn drawn_table(&self, st: &State, pos: usize) -> Option<Span> {
        let span = table_edit::table_at(st, pos)?.0;
        (self.open != Some(span.start)).then(|| span.clone())
    }

    /// Selects `sel` as the reader does, on the page: never half of a table.
    pub(super) fn set_selection(&mut self, sel: Selection) {
        let st = self.state();
        let sel = table_edit::normal(&st, sel, self.open);
        self.move_selection(self.in_file(&st, sel));
    }

    /// `sel`, or the cell a caret is at in a file's table drawn: it has no
    /// place in one. That is the first, or from the table's end the last
    /// row's.
    fn in_file(&self, st: &State, sel: Selection) -> Selection {
        if !sel.is_empty() || sel.cells.is_some() {
            return sel;
        }
        let Some((span, _)) = table_edit::table_at(st, sel.head).filter(|(span, _)| self.open != Some(span.start))
        else {
            return sel;
        };
        let Some(file) = self.file_table(st, sel.head) else { return sel };
        let row = if sel.head == span.end { file.rows - 1 } else { 0 };
        Selection::of_cells(span.start, single(Slot { row, column: 0 }))
    }

    /// Selects `sel`, a place in the source: a table shows its source if
    /// that is in no cell of it.
    pub(super) fn reveal(&mut self, sel: Selection) {
        self.move_selection(sel);
        self.set_selection(self.state().selection());
    }

    /// Puts the caret at `pos` of a table's source, which shows.
    pub(super) fn open_source(&mut self, pos: usize) {
        self.open = table_edit::table_at(&self.state(), pos).map(|(span, _)| span.start);
        self.set_selection(Selection::caret(pos));
    }

    fn move_selection(&mut self, sel: Selection) {
        self.just_loaded = false;
        let place = |ed: &Editor| ed.active().map(|slot| (ed.table_start(), slot, ed.cells().is_some()));
        let was = place(self);
        self.session.set_selection(sel);
        self.update_open(Came::Moved);
        if place(self) != was {
            self.session.break_undo_group();
        }
    }

    pub(super) fn table_start(&self) -> Option<usize> {
        let st = self.state();
        table_edit::table_at(&st, st.selection().head).map(|(span, _)| span.start)
    }

    /// Does what the table menu's item `id` says (see
    /// [`ACTIONS`](ops::ACTIONS)).
    pub fn table_action(&mut self, id: &str) {
        self.sync_selection();
        if let Some(op) = ops::action(id) {
            self.command(op);
            return self.focus();
        }
        let shown = match id {
            "source" => self.toggle_source(),
            "select_row" => self.select_whole(Some(Axis::Rows)),
            "select_column" => self.select_whole(Some(Axis::Columns)),
            "select_table" => self.select_whole(None),
            _ => Ok(()),
        };
        if let Err(why) = shown {
            self.say(why);
        }
        self.focus();
    }

    /// Does `op` to the caret's table, or says why it can't.
    fn try_to(&mut self, op: Op) {
        if let Err(why) = self.operate(op) {
            self.say(why);
        }
    }

    /// Does `op` to the caret's table, and says so, or why it can't.
    pub(super) fn command(&mut self, op: Op) {
        let done = self.operate(op);
        self.say(done.map_or_else(|why| why, |()| op.done()));
    }

    pub(super) fn say(&self, text: &str) {
        if let Some(f) = &self.on_message {
            f(text.to_owned());
        }
    }

    /// Selects every row, or column, that the selection touches, or all of
    /// the caret's table; it is drawn for that.
    fn select_whole(&mut self, axis: Option<Axis>) -> Result<(), &'static str> {
        let st = self.state();
        let start = self.table_start().ok_or(ops::NO_TABLE)?;
        if self.open == Some(start) {
            let caret = self.place_in(&st, st.selection().head).ok_or(NOT_DRAWN)?;
            self.open = None;
            self.set_selection(Selection::caret(caret));
        }
        let st = self.state();
        let (shape, rect) = self.shape(&st).zip(self.selected(&st)).ok_or(NOT_DRAWN)?;
        let (axis, run) = match axis {
            Some(Axis::Rows) => (Axis::Rows, rect.rows),
            Some(Axis::Columns) => (Axis::Columns, rect.columns),
            None => (Axis::Rows, 0..shape.rows),
        };
        self.select_run(axis, run.start, run.end - 1);
        Ok(())
    }

    /// Selects the rows or columns of the caret's table from `anchor` to
    /// `head`.
    pub(super) fn select_run(&mut self, axis: Axis, anchor: usize, head: usize) {
        let st = self.state();
        let Some(shape) = self.shape(&st) else { return };
        let slot = |at: usize, across: usize| match axis {
            Axis::Rows => Slot { row: at, column: across },
            Axis::Columns => Slot { row: across, column: at },
        };
        let across = if axis == Axis::Rows { shape.columns } else { shape.rows };
        self.select_cells(CellSpan { anchor: slot(anchor, 0), head: slot(head, across - 1) });
    }

    /// The actions a right click at a point of the window shows, and whether
    /// each applies; none off a table. The caret goes to the cell there, but
    /// if it is one of those selected.
    pub fn table_menu(&mut self, x: f64, y: f64) -> Vec<(&'static str, bool)> {
        // The menu may take the release.
        self.pointer_down = false;
        self.pressed_cell = None;
        if self.composing.is_some() {
            return Vec::new();
        }
        if std::mem::take(&mut self.holding_cells) {
            self.show_selection();
        } else if self.sync_selection() && self.render() {
            self.apply_selection();
        }
        let doc = self.root.owner_document();
        let node: Option<Node> = doc.and_then(|d| d.element_from_point(x as f32, y as f32)).map(Into::into);
        let cell = node.as_ref().and_then(|n| self.cell_under(n));
        let Some(table) = cell.map(|c| c.0).or_else(|| self.table_near(node.as_ref()?, x, y)) else {
            return Vec::new();
        };
        let at = cell.map(|(_, slot)| slot);
        let here = self.table_start() == Some(table);
        if !here || at.is_some_and(|slot| self.selected(&self.state()).is_none_or(|rect| !rect.holds(slot))) {
            self.go_to_cell(table, at, self.source_at_point(x, y));
        }
        self.table_items()
    }

    /// The table menu's actions, and whether each applies to what is
    /// selected.
    pub(super) fn table_items(&self) -> Vec<(&'static str, bool)> {
        let applies = |id| ops::action(id).is_none_or(|op| self.done(op).is_ok());
        ops::ACTIONS.iter().map(|(id, _)| (*id, applies(id))).collect()
    }

    /// Where the table starts that `node` is of, or whose source is at a
    /// point of the window.
    fn table_near(&self, node: &Node, x: f64, y: f64) -> Option<usize> {
        let el = node.dyn_ref::<Element>()?;
        if !self.root.contains(Some(node)) {
            return None;
        }
        match el.closest("[data-ts]").ok()? {
            Some(table) => self.with_map(|map| map.element_range(&table)).map(|(start, _)| start),
            None => table_edit::table_at(&self.state(), self.source_at_point(x, y)?).map(|(span, _)| span.start),
        }
    }

    /// Puts the caret in the table starting at `table`: in the cell `slot`,
    /// or the one nearest `pos`, and at `pos` if that is in its text.
    fn go_to_cell(&mut self, table: usize, slot: Option<Slot>, pos: Option<usize>) {
        self.set_selection(Selection::caret(table));
        let st = self.state();
        match slot.map(|slot| (slot, self.text_at(&st, slot))) {
            Some((_, Some(text))) => {
                let pos = pos.filter(|p| text.start <= *p && *p <= text.end);
                self.go(pos.unwrap_or(text.end));
            }
            Some((slot, None)) => self.select_cells(single(slot)),
            None => self.go(self.place_in(&st, pos.unwrap_or(table)).unwrap_or(table)),
        }
    }

    /// A press that opens the right-click menu; true if it is on a cell
    /// selected, which then stay so.
    pub(super) fn menu_press(&mut self, e: &MouseEvent) -> bool {
        let at = e.target().and_then(|t| t.dyn_into::<Node>().ok()).and_then(|n| self.cell_under(&n));
        let st = self.state();
        self.holding_cells = st.selection().cells.is_some()
            && at.is_some_and(|(table, slot)| {
                self.table_start() == Some(table) && self.selected(&st).is_some_and(|rect| rect.holds(slot))
            });
        self.holding_cells
    }

    /// Shows the source of the caret's table, or draws it again.
    pub(super) fn toggle_source(&mut self) -> Result<(), &'static str> {
        let st = self.state();
        let sel = st.selection();
        let start = self.table_start().ok_or(table_edit::ops::NO_TABLE)?;
        if self.open == Some(start) {
            let caret = self.place_in(&st, sel.head).ok_or(NOT_DRAWN)?;
            self.open = None;
            self.set_selection(Selection::caret(caret));
        } else {
            self.open = Some(start);
            // In a file's, at the end of its arguments.
            let end = |(span, t): (&Span, &rinee_core::rinc::ast::Table)| t.file().map(|_| span.end - 1);
            self.set_selection(match table_edit::table_at(&st, start).and_then(end) {
                Some(end) => Selection::caret(end),
                None => Selection::new(sel.anchor, sel.head),
            });
        }
        self.render();
        self.apply_selection();
        self.scroll_to_caret();
        self.close_completion();
        self.notify_selection();
        self.focus();
        Ok(())
    }

    /// Draws the table the last edit put in, rather than showing its source
    /// as that of one being typed.
    pub(super) fn draw_inserted(&mut self) {
        self.open = None;
        self.update_open(Came::Moved);
    }

    /// Which table shows its source, now that the state changed.
    pub(super) fn update_open(&mut self, came: Came) {
        self.open = table_edit::open_table(&self.state(), self.open, came);
    }

    /// `pos`, or, in a cell, the place it is at on the page, which doesn't
    /// have all of the source.
    pub(super) fn placed(&self, pos: usize) -> usize {
        let st = self.state();
        if self.drawn_table(&st, pos).is_some() { table_edit::text::place(&st, pos) } else { pos }
    }

    /// `e`, made from `st` by a command that knows nothing of cells, as it
    /// can be done to the cell it is in.
    pub(super) fn guarded(&self, st: &State, e: Edit) -> Edit {
        if self.drawn_table(st, st.selection().head).is_some() { text::guard(st, e) } else { e }
    }

    /// `text` pasted over the selection of `st`.
    pub(super) fn pasted(&self, st: &State, text: &str) -> Edit {
        let drawn = self.drawn_table(st, st.selection().range().start);
        drawn.and_then(|_| text::paste(st, text)).unwrap_or_else(|| edit::paste(st, text))
    }

    /// The code round the caret, in a cell, taken off while it is empty.
    pub(super) fn empty_code(&self, st: &State) -> Option<Edit> {
        self.drawn_table(st, st.selection().head)?;
        text::delete_empty_code(st)
    }

    /// The change `kind` (an `inputType`) makes with `text` in a cell, of
    /// `target` if the browser says; whether the caret is in one, and so
    /// nothing else is to be done.
    pub(super) fn cell_input(&mut self, kind: &str, typed: Option<&str>, target: Option<Range<usize>>) -> bool {
        if self.cells().is_some() {
            return self.cells_input(kind, typed);
        }
        if self.cell().is_none() {
            return false;
        }
        let st = self.state();
        let sel = st.selection().range();
        match kind {
            "insertText" => {
                let Some(typed) = typed else { return true };
                if !(self.pair_brackets && self.apply_some(text::bracket(&st, typed))) {
                    self.apply_some(text::put(&st, sel, typed, text::As::Typed, EditKind::Typing));
                    self.apply_some(text::pair(&self.state()));
                }
            }
            "insertReplacementText" => {
                let range = target.unwrap_or(sel);
                let edit = typed.and_then(|t| text::put(&st, range, t, text::As::Typed, EditKind::Other));
                self.apply_some(edit);
            }
            "insertFromDrop" => {
                self.apply_some(typed.map(|t| text::guard(&st, edit::paste(&st, t))));
            }
            "insertParagraph" | "insertLineBreak" => return true,
            k if k.starts_with("delete") => {
                let back = !k.contains("Forward");
                let step = matches!(k, "deleteContentBackward" | "deleteContentForward");
                let widen = |r| edit::widen_deletion(st.analysis().document(), r);
                let edit = match target.filter(|r| !step && !r.is_empty()) {
                    _ if !sel.is_empty() => text::delete(&st, widen(sel), EditKind::Other),
                    Some(r) => text::delete(&st, widen(r), EditKind::Other),
                    None => match text::delete_pair(&st).filter(|_| back && self.pair_brackets) {
                        Some(pair) => Some(Some(pair)),
                        None => text::delete_step(&st, back),
                    },
                };
                if !self.apply_some(edit.flatten()) {
                    return true;
                }
            }
            _ => return false,
        }
        self.after_edit();
        true
    }

    /// [`cell_input`](Self::cell_input) with cells selected: what is typed
    /// replaces the text of the active one.
    fn cells_input(&mut self, kind: &str, typed: Option<&str>) -> bool {
        let st = self.state();
        let edit = match kind {
            "insertText" | "insertReplacementText" => typed
                .zip(self.active_text(&st))
                .and_then(|(typed, range)| text::put(&st, range, typed, text::As::Typed, EditKind::Typing)),
            k if k.starts_with("delete") => {
                self.try_to(Op::Clear);
                return true;
            }
            k => return !k.starts_with("history"),
        };
        if self.apply_some(edit) {
            self.after_edit();
        }
        true
    }

    /// Where the text of the active one of the cells selected is, if its
    /// row's source has it.
    fn active_text(&self, st: &State) -> Option<Span> {
        let sel = st.selection();
        let Slot { row, column } = sel.cells?.anchor;
        let row = table_edit::table_at(st, sel.head)?.1.grid()?.rows.get(row)?;
        table_edit::written(row, column).then(|| row.cells[column].span.clone())
    }

    /// What copying gives in a cell or of cells: text, and HTML of cells.
    /// `None` too for cells of a file's table that aren't drawn yet.
    pub(super) fn copied_cells(&self) -> Option<(String, Option<String>)> {
        let st = self.state();
        let sel = st.selection();
        if sel.cells.is_some() {
            let rect = self.selected(&st)?;
            let file = table_edit::table_at(&st, sel.head)?.1.file().is_some();
            let (tabs, html) = if file { self.file_cells(&rect)? } else { text::cells_text(&st, &rect) };
            return Some((tabs, Some(html)));
        }
        self.cell().filter(|_| !sel.is_empty())?;
        // A bold word with its markers, as in a paragraph.
        let range = edit::widen_deletion(st.analysis().document(), sel.range());
        Some((text::copied(&st, range), None))
    }

    /// The cells of `rect` of a file's table, as `cells_text` gives another's:
    /// the page has their text, the source doesn't. `None` if it lacks one.
    fn file_cells(&self, rect: &Rect) -> Option<(String, String)> {
        let (mut tabs, mut html) = (String::new(), String::from("<table>"));
        for row in rect.rows.clone() {
            html += "<tr>";
            if row > rect.rows.start {
                tabs.push('\n');
            }
            let tag = if row == 0 { "th" } else { "td" };
            for column in rect.columns.clone() {
                if column > rect.columns.start {
                    tabs.push('\t');
                }
                let cell = self.cell_element(Slot { row, column })?;
                tabs += &dom::lines_of(&cell).join(" ").replace('\t', " ");
                html += &format!("<{tag}>{}</{tag}>", cell.inner_html());
            }
            html += "</tr>";
        }
        Some((tabs, html + "</table>"))
    }

    /// Pastes `put` over the active one's text, with cells selected; false
    /// if none are.
    pub(super) fn paste_over_cell(&mut self, put: &str) -> bool {
        if self.cells().is_none() {
            return false;
        }
        let st = self.state();
        let edit = self.active_text(&st).and_then(|at| text::put(&st, at, put, text::As::Rin, EditKind::Other));
        if self.apply_some(edit) {
            self.after_edit();
        }
        true
    }

    /// Commits `data`, composed over the selection of `st`; `None` if that
    /// isn't in a cell.
    pub(super) fn composed_in_cell(&self, st: &State, data: &str) -> Option<Edit> {
        let sel = match st.selection().cells {
            Some(_) => self.active_text(st)?,
            None => st.selection().range(),
        };
        self.drawn_table(st, sel.start)?;
        text::put(st, sel, data, text::As::Typed, EditKind::Other)
    }

    /// Text put at `to` by a drop, which `from` is that of when it comes from
    /// this document; `None` where there is no place for it.
    pub(super) fn dropped(
        &self,
        st: &State,
        from: Option<Range<usize>>,
        to: usize,
        put: &str,
        copy: bool,
    ) -> Option<Edit> {
        let to = self.placed(to);
        let drawn = self.drawn_table(st, to).filter(|t| t.start < to && to < t.end);
        if drawn.is_some() && table_edit::cell_at(st, to).is_none() {
            return None;
        }
        let Some(from) = from else {
            let e = edit::drop_text(st, to, put);
            return Some(if drawn.is_some() { text::guard(st, e) } else { e });
        };
        let of_cells = drawn.is_some() || self.drawn_table(st, from.start).is_some();
        if of_cells && let Some(e) = text::moved(st, from.clone(), to, copy) {
            return Some(e);
        }
        let e = edit::move_text(st, from, to, copy);
        Some(if of_cells { text::guard(st, e) } else { e })
    }

    /// Deletes from the caret to the end of its cell, or the text selected;
    /// what that was, or `None` if the caret is in no cell.
    pub(super) fn kill_in_cell(&mut self) -> Option<String> {
        if self.cells().is_some() {
            return Some(std::mem::take(&mut self.killed));
        }
        self.cell()?;
        let st = self.state();
        let sel = st.selection().range();
        let end = table_edit::cell_at(&st, sel.start)?.1.span.end;
        let range = if sel.is_empty() { sel.start..end.max(sel.start) } else { sel };
        let killed = text::copied(&st, range.clone());
        self.apply_some(text::delete(&st, range, EditKind::Other).flatten());
        Some(killed)
    }

    /// Keys in a cell, or with cells selected; true when handled.
    pub(super) fn cell_key(&mut self, e: &KeyboardEvent) -> bool {
        let key = e.key();
        if e.alt_key() && !e.meta_key() && !e.ctrl_key() && !e.shift_key() && self.cells().is_some() {
            let right = key == "ArrowRight";
            if right || key == "ArrowLeft" {
                self.command(Op::MoveColumns { right });
                e.prevent_default();
                return true;
            }
        }
        let ours = matches!(key.as_str(), "Tab" | "Enter" | "Escape" | "Backspace" | "Delete");
        if e.meta_key() || e.ctrl_key() || e.alt_key() || !(ours || key.starts_with("Arrow")) {
            return false;
        }
        // The find bar closes first.
        if key == "Escape" && self.search.is_some() {
            return false;
        }
        self.sync_selection();
        let handled = match (self.cells(), self.cell()) {
            (Some(cells), _) => self.selected_key(&key, e.shift_key(), cells),
            (None, Some(slot)) => self.editing_key(&key, e.shift_key(), slot),
            _ => false,
        };
        if handled {
            e.prevent_default();
        }
        handled
    }

    /// A key with the caret in the cell `slot`.
    fn editing_key(&mut self, key: &str, shift: bool, slot: Slot) -> bool {
        let st = self.state();
        let sel = st.selection();
        match key {
            "Enter" if shift => {}
            "Enter" | "Escape" => self.select_cells(single(slot)),
            "Tab" => match self.next_cell(&st, slot, shift) {
                Some(to) => self.go(self.text_at(&st, to).map_or(sel.head, |t| t.end)),
                None if !shift => self.try_to(Op::AppendRow),
                None => {}
            },
            "Backspace" | "Delete" => return false,
            _ if !shift && !sel.is_empty() => return false,
            "ArrowLeft" | "ArrowRight" => {
                let back = key == "ArrowLeft";
                let Some(text) = self.text_at(&st, slot) else { return false };
                let at_edge = if back { sel.head <= text.start } else { sel.head >= text.end };
                if !at_edge {
                    return false;
                }
                if shift {
                    return self.extend_from(slot, if back { Dir::Left } else { Dir::Right });
                }
                match self.next_cell(&st, slot, back).and_then(|to| self.text_at(&st, to)) {
                    Some(to) => self.go(if back { to.end } else { to.start }),
                    None => self.leave_table(!back),
                }
            }
            _ => {
                let down = key == "ArrowDown";
                let dom::Step::Edge { x } = dom::cell_line_step(down) else { return false };
                match self.cell_beside(&st, slot, down, x) {
                    Some(to) if shift => self.select_cells(CellSpan { anchor: slot, head: to }),
                    Some(to) => self.go_into(to, x, down),
                    None if shift => return false,
                    None => self.leave_table(down),
                }
            }
        }
        true
    }

    /// A key with `cells` selected.
    fn selected_key(&mut self, key: &str, shift: bool, cells: CellSpan) -> bool {
        let st = self.state();
        match key {
            "Enter" if shift => {}
            "Enter" => match self.active_text(&st) {
                Some(text) => self.go(text.end),
                None => self.open_missing(&st, cells.anchor),
            },
            "Escape" => self.leave_table(true),
            "Tab" => match self.next_cell(&st, cells.anchor, shift) {
                Some(to) => self.select_cells(single(to)),
                None if !shift && self.file_table(&st, st.selection().head).is_some() => self.leave_table(true),
                None if !shift => match self.operate(Op::AppendRow) {
                    Ok(()) => drop(self.cell().map(|slot| self.select_cells(single(slot)))),
                    Err(why) => self.say(why),
                },
                None => {}
            },
            "Backspace" | "Delete" => self.try_to(Op::Clear),
            _ => {
                let dir = match key {
                    "ArrowLeft" => Dir::Left,
                    "ArrowRight" => Dir::Right,
                    "ArrowUp" => Dir::Up,
                    _ => Dir::Down,
                };
                if shift {
                    self.extend_from(cells.anchor, dir);
                } else if let Some(to) = self.shape(&st).and_then(|s| s.step(cells.anchor, dir)) {
                    self.select_cells(single(to));
                }
            }
        }
        true
    }

    /// Selects the cells from `anchor` to the next one that way from the
    /// last there; false when there is none.
    fn extend_from(&mut self, anchor: Slot, dir: Dir) -> bool {
        let st = self.state();
        let Some(shape) = self.shape(&st) else { return false };
        let cells = st.selection().cells.unwrap_or(single(anchor));
        let was = shape.rect(cells);
        let mut head = cells.head;
        // Past what a merged cell already takes in.
        while let Some(next) = shape.step(head, dir) {
            head = next;
            if shape.rect(CellSpan { anchor, head }) != was {
                self.select_cells(CellSpan { anchor, head });
                return true;
            }
        }
        false
    }

    /// Shows the source where a cell its row lacks goes.
    fn open_missing(&mut self, st: &State, slot: Slot) {
        let grid = table_edit::table_at(st, st.selection().head).and_then(|(_, t)| t.grid());
        let Some(row) = grid.and_then(|g| g.rows.get(slot.row)) else { return };
        self.open_source(table_edit::missing(row, slot.column).start);
        self.show_selection();
    }

    /// What draws the file's table `pos` is in.
    fn need_at(&self, pos: usize) -> Option<Need> {
        let st = self.state();
        let (span, table) = table_edit::table_at(&st, pos)?;
        let page = ChartPage::of(st.snapshot(), self.resources());
        Some(page.of_source(&st.text()[span.clone()], Some(&table.file()?.path)))
    }

    /// What is drawn of the caret's table, if it is a file's.
    pub(super) fn file_drawing(&self) -> Option<FileDrawing> {
        let st = self.state();
        let head = st.selection().head;
        let drawing = self.drawings.shown(&self.need_at(head)?)?.clone();
        let (span, table) = table_edit::table_at(&st, head)?;
        let file = table.file()?;
        Some(FileDrawing { start: span.start, path: file.path.clone(), named: file.columns.is_some(), drawing })
    }

    /// Shows `was`, what [`file_drawing`](Self::file_drawing) gave before a
    /// change to the caret's table, until the table is drawn as it is now.
    pub(super) fn stand_in(&mut self, was: Option<FileDrawing>) {
        let Some(FileDrawing { start, path, named, drawing }) = was else { return };
        let st = self.state();
        let head = st.selection().head;
        let table = table_edit::table_at(&st, head).filter(|(span, _)| span.start == start);
        let Some(file) = table.and_then(|(_, t)| t.file()).filter(|f| f.path == path) else { return };
        let Some(need) = self.need_at(head) else { return };
        // Its cells are selected and copied by where their columns are now.
        // Those of all the file's that `was` didn't draw are known only from
        // the last time they were.
        let drawing = match &file.columns {
            Some(columns) => drawing.arranged(&columns.iter().map(|c| c.value.clone()).collect::<Vec<_>>()),
            None if named => {
                let Some(columns) = self.drawings.columns(&need) else { return };
                drawing.arranged(columns)
            }
            None => drawing,
        };
        self.drawings.stand_in(&need, drawing);
    }

    /// Does `op` to the caret's table, or gives why it can't.
    fn operate(&mut self, op: Op) -> Result<(), &'static str> {
        let e = self.done(op)?;
        let was = self.file_drawing();
        self.apply(e);
        self.stand_in(was);
        self.after_edit();
        Ok(())
    }

    /// Selects `cells` of the caret's table; the first of them is the active
    /// one.
    pub(super) fn select_cells(&mut self, cells: CellSpan) {
        self.hold_cells(cells);
        self.show_selection();
    }

    /// Selects `cells`, showing it once the page is drawn.
    fn hold_cells(&mut self, cells: CellSpan) {
        if let Some(table) = self.table_start() {
            self.hold_cells_of(table, cells);
        }
    }

    /// Selects `cells` of the table starting at `table`.
    fn hold_cells_of(&mut self, table: usize, cells: CellSpan) {
        let st = self.state();
        // Of a merged cell, the first has the text.
        let anchor = self.shape_at(&st, table).map_or(cells.anchor, |shape| shape.own(shape.clamp(cells).anchor));
        let at = cell_text(&st, table, anchor).map_or(table, |t| t.end);
        self.set_selection(Selection::of_cells(at, CellSpan { anchor, ..cells }));
    }

    /// The caret at `pos`, in view.
    fn go(&mut self, pos: usize) {
        self.set_selection(Selection::caret(pos));
        self.show_selection();
    }

    /// Shows the selection just set, in view.
    fn show_selection(&mut self) {
        self.render();
        self.apply_selection();
        self.scroll_to_caret();
        self.close_stale_completion();
        self.notify_selection();
    }

    /// Selects the rows the selection touches, if it is in a table drawn.
    pub(super) fn select_rows(&mut self) -> bool {
        self.in_table() && self.select_whole(Some(Axis::Rows)).is_ok()
    }

    /// The rectangle of the cells selected, or of the caret's.
    pub(super) fn selected(&self, st: &State) -> Option<Rect> {
        let cells = st.selection().cells.or_else(|| self.cell().map(single))?;
        Some(self.shape(st)?.rect(cells))
    }

    /// After the page's own Select All in a table: the cell's text, then all
    /// the table's cells, then the document. False if it wasn't that.
    pub(super) fn select_more(&mut self) -> bool {
        if !self.in_table() || dom_selection() == *self.dom_selection.borrow() || !dom::all_selected(&self.root) {
            return false;
        }
        let st = self.state();
        let sel = st.selection();
        let text = self.cell().and_then(|slot| self.text_at(&st, slot)).unwrap_or_default();
        let Some(shape) = self.shape(&st) else { return false };
        let (rows, columns) = (shape.rows, shape.columns);
        if sel.cells.is_none() && !text.is_empty() && sel.range() != text {
            self.set_selection(Selection::new(text.start, text.end));
            self.show_selection();
        } else if self.selected(&st) != Some(Rect { rows: 0..rows, columns: 0..columns }) || sel.cells.is_none() {
            let head = Slot { row: rows - 1, column: columns - 1 };
            self.select_cells(CellSpan { anchor: Slot { row: 0, column: 0 }, head });
        } else {
            self.set_selection(Selection::new(0, st.text().len()));
            self.show_selection();
        }
        true
    }

    /// The shape of the caret's table.
    pub(super) fn shape<'a>(&self, st: &'a State) -> Option<Shape<'a>> {
        self.shape_at(st, st.selection().head)
    }

    /// The shape of the table whose source `pos` is in.
    pub(super) fn shape_at<'a>(&self, st: &'a State, pos: usize) -> Option<Shape<'a>> {
        match table_edit::table_at(st, pos)?.1.grid() {
            Some(grid) => Some(Shape::of(grid)),
            None => self.file_table(st, pos).map(|f| Shape::of_file(f.rows, f.columns.len())),
        }
    }

    /// Where the text of the cell `slot` of the caret's table is.
    fn text_at(&self, st: &State, slot: Slot) -> Option<Span> {
        cell_text(st, st.selection().head, slot)
    }

    fn is_file(&self, table: usize) -> bool {
        table_edit::table_at(&self.state(), table).is_some_and(|(_, t)| t.file().is_some())
    }

    // ---- the pointer ----

    /// The cell drawn that `node` is in, and where its table starts.
    fn cell_under(&self, node: &Node) -> Option<(usize, Slot)> {
        let (cell, slot) = dom::slot_at(node)?;
        let table = cell.closest("[data-ts]").ok()??;
        let (start, _) = self.with_map(|map| map.element_range(&table))?;
        Some((start, slot))
    }

    /// A press on `node`: with `shift` it selects the cells from the active
    /// one to it, and true is returned; else a drag may select from it.
    pub(super) fn cell_press(&mut self, node: &Node, shift: bool) -> bool {
        let at = self.cell_under(node);
        if shift
            && let Some((table, slot)) = at
            && self.table_start() == Some(table)
            && let Some(anchor) = self.cells().map(|c| c.anchor).or(self.cell())
            && (self.cells().is_some() || anchor != slot)
        {
            self.pressed_cell = Some(PressedCell { table, slot: anchor, claimed: false });
            self.holding_cells = true;
            self.hold_cells(CellSpan { anchor, head: slot });
            self.paint_cells();
            return true;
        }
        let pressed = at.map(|(table, slot)| PressedCell { table, slot, claimed: false });
        self.pressed_cell = pressed.filter(|_| !shift);
        if let Some((table, slot)) = at.filter(|_| !shift)
            && self.is_file(table)
        {
            // Its text isn't edited: a press selects it at once.
            self.holding_cells = true;
            self.hold_cells_of(table, single(slot));
            self.paint_cells();
            dom::focus_without_scroll(&self.root);
            return true;
        }
        if self.cells().is_some() && !shift {
            // The browser's own selection is of the active cell's text: a
            // press on that would start dragging it.
            self.set_selection(Selection::caret(self.state().selection().head));
            self.apply_selection();
        }
        false
    }

    /// The pointer moved over `node` since a press in a cell: over another
    /// one, cells are selected; else it is the browser's selection.
    pub(super) fn cell_drag(&mut self, node: &Node) {
        let Some(PressedCell { table, slot: anchor, .. }) = self.pressed_cell else { return };
        match self.cell_under(node) {
            Some((start, head)) if start == table && head != anchor => {
                let cells = CellSpan { anchor, head };
                if self.cells() != Some(cells) {
                    self.holding_cells = true;
                    self.hold_cells_of(table, cells);
                    self.paint_cells();
                }
            }
            _ if self.is_file(table) => {
                let back = CellSpan { anchor, head: anchor };
                if self.cells() != Some(back) {
                    self.hold_cells_of(table, back);
                    self.paint_cells();
                }
            }
            // The browser's selection comes after this.
            _ if self.holding_cells => {
                self.holding_cells = false;
                self.session.set_selection(Selection::caret(self.state().selection().head));
                self.paint_cells();
            }
            _ => {}
        }
    }

    /// The button was released at a point of the window; true if that ends
    /// a drag from a cell to another, or out of its table, all of which is
    /// selected then with the text up to there.
    pub(super) fn cell_release(&mut self, x: f64, y: f64) -> bool {
        let pressed = self.pressed_cell.take();
        if std::mem::take(&mut self.holding_cells) {
            self.show_selection();
            return true;
        }
        let st = self.state();
        let pressed = pressed.filter(|p| !p.claimed);
        let Some((pressed, head)) = pressed.zip(self.source_at_point(x, y)) else { return false };
        let Some((span, _)) = table_edit::table_at(&st, pressed.table) else { return false };
        if span.start <= head && head <= span.end {
            return false;
        }
        let anchor = if head < span.start { span.end } else { span.start };
        self.set_selection(Selection::new(anchor, head));
        self.show_selection();
        true
    }

    // ---- what shows ----

    /// Marks the cells selected in the page, whose own selection and caret
    /// don't show then.
    pub(super) fn paint_cells(&self) {
        let cells = self.cells();
        let _ = self.root.class_list().toggle_with_force("cells", cells.is_some());
        let each = |el: &Element, selector: &str, f: &dyn Fn(Element)| {
            if let Ok(found) = el.query_selector_all(selector) {
                (0..found.length()).filter_map(|i| found.get(i)?.dyn_into().ok()).for_each(f);
            }
        };
        if self.cells_painted.replace(cells.is_some()) {
            each(&self.root, "[aria-selected]", &|el| {
                for name in ["aria-selected", "data-edge", "data-active"] {
                    let _ = el.remove_attribute(name);
                }
            });
        }
        let st = self.state();
        let Some((cells, table)) = cells.zip(self.table_element()) else { return };
        let Some(shape) = self.shape(&st) else { return };
        let rect = shape.rect(cells);
        each(&table, "[data-cell]", &|el| {
            let Some(slot) = dom::slot_of(&el).filter(|slot| rect.holds(*slot)) else { return };
            let _ = el.set_attribute("aria-selected", "true");
            // Which of its sides the outline round them all is on.
            let cell = shape.extent(slot);
            let sides = [
                ("top", cell.rows.start == rect.rows.start),
                ("bottom", cell.rows.end == rect.rows.end),
                ("left", cell.columns.start == rect.columns.start),
                ("right", cell.columns.end == rect.columns.end),
            ];
            let sides: Vec<&str> = sides.into_iter().filter_map(|(side, on)| on.then_some(side)).collect();
            let _ = el.set_attribute("data-edge", &sides.join(" "));
            if slot == cells.anchor && cell != rect {
                let _ = el.set_attribute("data-active", "");
            }
        });
    }

    /// Where the page's selection is while cells are selected: over the
    /// active one's text, so that an input method replaces it.
    pub(super) fn active_points(&self) -> Option<((Node, u32), (Node, u32))> {
        let cell = self.cell_element(self.cells()?.anchor)?;
        if cell.text_content().is_none_or(|t| t.is_empty()) {
            // Of a file's table, or one its row lacks, the cell itself.
            let run: Node = cell.query_selector("[data-o]").ok()?.unwrap_or(cell).into();
            return Some(((run.clone(), 0), (run, 0)));
        }
        let cell: Node = cell.into();
        let end = cell.child_nodes().length();
        Some(((cell.clone(), 0), (cell, end)))
    }

    /// Brings the cell the selection is in, or goes to, into view across a
    /// table wider than the page; where it is, if cells are selected.
    pub(super) fn show_cell(&self) -> Option<web_sys::DomRect> {
        let cells = self.cells();
        let cell = self.cell_element(cells.map(|c| c.head).or_else(|| self.cell())?)?;
        dom::scroll_across(&cell);
        cells.map(|_| cell.get_bounding_client_rect())
    }

    /// The next cell the source has, or the one before.
    fn next_cell(&self, st: &State, mut slot: Slot, back: bool) -> Option<Slot> {
        let shape = self.shape(st)?;
        let grid = table_edit::table_at(st, st.selection().head)?.1.grid();
        loop {
            slot = shape.tab(slot, back)?;
            if grid.is_none_or(|g| table_edit::written(&g.rows[slot.row], slot.column)) {
                return Some(slot);
            }
        }
    }

    /// The cell below `slot`'s, or above it, that is at `x` on the page.
    fn cell_beside(&self, st: &State, slot: Slot, down: bool, x: f64) -> Option<Slot> {
        let grid = table_edit::table_at(st, st.selection().head)?.1.grid()?;
        let shape = Shape::of(grid);
        let columns = shape.extent(slot).columns;
        let at_x = |slot: &Slot| {
            let r = self.cell_element(*slot).map(|c| c.get_bounding_client_rect());
            r.is_some_and(|r| r.left() <= x && x < r.right())
        };
        let mut from = slot;
        loop {
            let next = shape.step(from, if down { Dir::Down } else { Dir::Up })?;
            let across = columns.clone().map(|column| shape.own(Slot { row: next.row, column }));
            let to = across.clone().find(at_x).unwrap_or(next);
            if table_edit::written(&grid.rows[to.row], to.column) {
                return Some(to);
            }
            from = to;
        }
    }

    /// The caret in the cell `slot` of the caret's table: at `x` in its first
    /// line, or its last from below; else at the end of its text.
    fn go_into(&mut self, slot: Slot, x: f64, down: bool) {
        let Some(cell) = self.cell_element(slot) else { return };
        // A place on the page can only be found where it is in view.
        self.scroll_into_view(cell.get_bounding_client_rect());
        let at = dom::place_in_cell(&cell, x, down);
        let at = at.and_then(|(node, offset)| self.with_map(|map| map.to_source(&node, offset)));
        let st = self.state();
        if let Some(pos) = at.or_else(|| Some(self.text_at(&st, slot)?.end)) {
            self.go(self.placed(pos));
        }
    }

    /// The element of the caret's table, drawn.
    fn table_element(&self) -> Option<Element> {
        self.drawn_at(self.table_start()?)
    }

    /// The element of the table starting at `start`, if it is drawn.
    pub(super) fn drawn_at(&self, start: usize) -> Option<Element> {
        let i = self.view.partition_point(|b| b.span.start <= start).checked_sub(1)?;
        let (block, base) = (self.elems.get(i)?, self.view[i].span.start);
        block.query_selector(&format!("[data-ts='{}']", start - base)).ok()?
    }

    /// The element of the cell `slot` of the caret's table.
    fn cell_element(&self, slot: Slot) -> Option<Element> {
        let Slot { row, column } = self.shape(&self.state())?.own(slot);
        self.table_element()?.query_selector(&format!("[data-cell='{row},{column}']")).ok()?
    }

    /// The caret out of its table, after it or before.
    fn leave_table(&mut self, after: bool) {
        let st = self.state();
        let Some(span) = self.drawn_table(&st, st.selection().head) else { return };
        match table_edit::leave(&st, &span, after) {
            Left::Caret(pos) => self.go(pos),
            Left::Add(e) => {
                self.apply(e);
                self.after_edit();
            }
        }
    }
}
