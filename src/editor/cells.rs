//! Editing a table where it is drawn: the selection, keys and input in its
//! cells. What they do to the source is `rinee_core::table_edit`'s.

use rinee_core::rinc::ast::Span;
use rinee_core::session::Slot;
use rinee_core::table_edit::{self, Came, Dir, Left, Shape, text};

use super::*;

impl Editor {
    /// The cell of a drawn table that the caret is in, or all the text
    /// selected.
    pub(super) fn cell(&self) -> Option<Slot> {
        let st = self.state();
        let sel = st.selection().range();
        let (slot, cell) = table_edit::cell_at(&st, sel.start)?;
        (sel.end <= cell.extent.end && self.drawn_table(&st, sel.start).is_some()).then_some(slot)
    }

    /// Where the table `pos` is in is, if it is drawn.
    fn drawn_table(&self, st: &State, pos: usize) -> Option<Span> {
        let span = table_edit::table_at(st, pos)?.0;
        (self.open != Some(span.start)).then(|| span.clone())
    }

    /// Selects `sel` as the reader does, on the page: never half of a table.
    pub(super) fn set_selection(&mut self, sel: Selection) {
        self.move_selection(|st, open| table_edit::normal(st, sel, open));
    }

    /// Selects `sel`, a place in the source: a table shows its source if
    /// that is in no cell of it.
    pub(super) fn reveal(&mut self, sel: Selection) {
        self.move_selection(|_, _| sel);
        self.set_selection(self.state().selection());
    }

    /// Puts the caret at `pos` of a table's source, which shows.
    pub(super) fn open_source(&mut self, pos: usize) {
        self.open = table_edit::table_at(&self.state(), pos).map(|(span, _)| span.start);
        self.set_selection(Selection::caret(pos));
    }

    fn move_selection(&mut self, to: impl FnOnce(&State, Option<usize>) -> Selection) {
        let place = |ed: &Editor| ed.cell().map(|slot| (ed.table_start(), slot));
        let was = place(self);
        let sel = to(&self.state(), self.open);
        self.session.set_selection(sel);
        self.update_open(Came::Moved);
        if place(self) != was {
            self.session.break_undo_group();
        }
    }

    fn table_start(&self) -> Option<usize> {
        let st = self.state();
        table_edit::table_at(&st, st.selection().head).map(|(span, _)| span.start)
    }

    /// Does what the table menu's item `id` says (see
    /// [`ACTIONS`](table_edit::ops::ACTIONS)), or gives why it can't.
    pub fn table_action(&mut self, id: &str) -> Result<(), String> {
        self.sync_selection();
        if id == "source" { self.toggle_source() } else { Ok(()) }
    }

    /// Shows the source of the caret's table, or draws it again.
    fn toggle_source(&mut self) -> Result<(), String> {
        let st = self.state();
        let sel = st.selection();
        let start = self.table_start().ok_or(table_edit::ops::NO_TABLE)?;
        if self.open == Some(start) {
            let caret = table_edit::nearest_cell(&st, sel.head).ok_or("This table has no cells to draw.")?;
            self.open = None;
            self.set_selection(Selection::caret(caret));
        } else {
            self.open = Some(start);
            self.set_selection(Selection::new(sel.anchor, sel.head));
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

    /// The change `kind` (an `inputType`) makes with `text` in a cell, of
    /// `target` if the browser says; whether the caret is in one, and so
    /// nothing else is to be done.
    pub(super) fn cell_input(&mut self, kind: &str, typed: Option<&str>, target: Option<Range<usize>>) -> bool {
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

    /// Commits `data`, composed over the selection of `st`; `None` if that
    /// isn't in a cell.
    pub(super) fn composed_in_cell(&self, st: &State, data: &str) -> Option<Edit> {
        let sel = st.selection().range();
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
        self.cell()?;
        let st = self.state();
        let sel = st.selection().range();
        let end = table_edit::cell_at(&st, sel.start)?.1.span.end;
        let range = if sel.is_empty() { sel.start..end.max(sel.start) } else { sel };
        let killed = text::copied(&st, range.clone());
        self.apply_some(text::delete(&st, range, EditKind::Other).flatten());
        Some(killed)
    }

    /// Keys in a cell; true when handled.
    pub(super) fn cell_key(&mut self, e: &KeyboardEvent) -> bool {
        if e.meta_key() || e.ctrl_key() || e.alt_key() {
            return false;
        }
        let key = e.key();
        if !matches!(key.as_str(), "Tab" | "Enter") && (e.shift_key() || !key.starts_with("Arrow")) {
            return false;
        }
        self.sync_selection();
        let Some(slot) = self.cell() else { return false };
        let st = self.state();
        match key.as_str() {
            "Enter" => {}
            "Tab" => {
                if let Some(to) = self.next_cell(&st, slot, e.shift_key()) {
                    self.go(to.end);
                }
            }
            _ if !st.selection().is_empty() => return false,
            "ArrowLeft" | "ArrowRight" => {
                let back = key == "ArrowLeft";
                let head = st.selection().head;
                let Some((_, cell)) = table_edit::cell_at(&st, head) else { return false };
                let at_edge = if back { head <= cell.span.start } else { head >= cell.span.end };
                if !at_edge {
                    return false;
                }
                match self.next_cell(&st, slot, back) {
                    Some(to) => self.go(if back { to.end } else { to.start }),
                    None => self.leave_table(!back),
                }
            }
            _ => {
                let down = key == "ArrowDown";
                let dom::Step::Edge { x } = dom::cell_line_step(down) else { return false };
                match self.cell_beside(&st, slot, down, x) {
                    Some(to) => self.go_into(to, x, down),
                    None => self.leave_table(down),
                }
            }
        }
        e.prevent_default();
        true
    }

    /// The caret at `pos`, in view.
    fn go(&mut self, pos: usize) {
        self.set_selection(Selection::caret(pos));
        self.render();
        self.apply_selection();
        self.scroll_to_caret();
        self.close_stale_completion();
        self.notify_selection();
    }

    /// The text of the next cell its source has, or of the one before.
    fn next_cell(&self, st: &State, mut slot: Slot, back: bool) -> Option<Span> {
        let grid = table_edit::table_at(st, st.selection().head)?.1.grid()?;
        let shape = Shape::of(grid);
        loop {
            slot = shape.tab(slot, back)?;
            if table_edit::written(&grid.rows[slot.row], slot.column) {
                return Some(grid.rows[slot.row].cells[slot.column].span.clone());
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
        let end = || {
            let grid = table_edit::table_at(&st, st.selection().head)?.1.grid()?;
            Some(grid.rows[slot.row].cells[slot.column].span.end)
        };
        if let Some(pos) = at.or_else(end) {
            self.go(self.placed(pos));
        }
    }

    /// The element of the cell `slot` of the caret's table.
    fn cell_element(&self, slot: Slot) -> Option<Element> {
        let start = self.table_start()?;
        let i = self.view.partition_point(|b| b.span.start <= start).checked_sub(1)?;
        let (block, base) = (self.elems.get(i)?, self.view[i].span.start);
        let Slot { row, column } = slot;
        block.query_selector(&format!("[data-ts='{}'] [data-cell='{row},{column}']", start - base)).ok()?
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
