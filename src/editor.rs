//! The editing surface: a contenteditable element whose content is always
//! rendered from the source buffer. Every input is intercepted and applied
//! to the buffer, then the view is re-rendered and the caret restored.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::{Rc, Weak};

use rinee_core::drawings::{Drawing, Drawings, Need};
use rinee_core::edit::{self, PathKind};
use rinee_core::export::{ChartRequest, DataRequest, DrawRequest, FormulaRequest};
use rinee_core::find::{self, FindOptions};
use rinee_core::html::{self, RefTarget, Resources, ViewBlock};
use rinee_core::interact::clicks::{Clicks, Press};
use rinee_core::interact::{self, Effect, Gesture, GestureKind, Outcome, Scroll};
use rinee_core::rinc::Color;
use rinee_core::rinc::ast::BlockKind;
use rinee_core::rinc::math::{Mode, Standalone};
use rinee_core::session::{
    Anchor, Change, Committed, Edit, EditKind, Rejected, Replace, ResourceContext, Selection, Session, SessionId, Slot,
    Snapshot, State, Version,
};
use rinee_core::table_edit::ops::Op;
use rinee_core::table_edit::{self, Came};
use rinee_core::tables::{Budget, Cost};
use rinee_core::{cell_patch, outline, refs};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use web_sys::{
    ClipboardEvent, CompositionEvent, Element, Event, EventTarget, HtmlElement, HtmlTemplateElement, InputEvent,
    KeyboardEvent, MouseEvent, Node, StaticRange,
};

use crate::{dom, tauri};

mod cells;
pub mod controls;

/// What the status bar shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub words: usize,
    /// Words in the selection (0 without one).
    pub selected_words: usize,
    pub chars: usize,
    pub dirty: bool,
    pub path: Option<String>,
    pub find: FindStatus,
    pub outline: Vec<Heading>,
    /// The outline entry of the section the caret is in.
    pub section: Option<usize>,
    /// Labels offered for the reference being typed.
    pub completion: Option<CompletionStatus>,
    /// How many errors and warnings the document has.
    pub errors: usize,
    pub warnings: usize,
    /// The declared sources, for the Sources pane.
    pub sources: Vec<rinee_core::sources::Listed>,
}

/// An outline entry. Its places are anchors: they find the heading only in
/// the text they were taken from.
#[derive(Clone, Debug, PartialEq)]
pub struct Heading {
    pub level: u8,
    pub title: String,
    /// The section number, when headings are numbered.
    pub number: Option<String>,
    /// Where the heading's line starts.
    pub start: Anchor,
    /// Where its text starts (after the `#` marks).
    pub text_start: Anchor,
}

/// Labels offered while typing a reference, and where to show them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CompletionStatus {
    /// (label, what a reference to it reads as)
    pub items: Vec<(String, String)>,
    pub selected: usize,
}

/// An open completion.
struct Completion {
    /// What it was offered for: accepting edits this state, or nothing.
    state: State,
    /// The token around the caret, which accepting replaces.
    range: std::ops::Range<usize>,
    /// The caret it was offered at.
    caret: usize,
    items: Vec<Offer>,
    selected: usize,
}

/// Something completion may write: as shown, and what accepting writes in
/// place of the token, the caret `caret` bytes from its start after.
#[derive(Clone, Debug)]
struct Offer {
    label: String,
    detail: String,
    insert: String,
    caret: usize,
}

impl Offer {
    /// One of Rinee's own: its label is what it writes.
    fn plain((label, detail): (String, String)) -> Offer {
        Offer { caret: label.len(), insert: label.clone(), label, detail }
    }
}

/// Where the open search stands: the current match (0-based) of how many.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FindStatus {
    pub current: Option<usize>,
    pub total: usize,
}

/// An open search.
struct Search {
    query: String,
    opts: FindOptions,
    /// The buffer revision `matches` were computed at.
    version: Version,
    matches: Vec<std::ops::Range<usize>>,
    current: Option<usize>,
}

/// Painting this many highlights is plenty; beyond it they only slow typing.
const MAX_PAINTED_MATCHES: usize = 1000;

/// How many typeset formulas the editor keeps. Past it they are let go,
/// and those still shown are typeset again.
const MATH_CACHE_LIMIT: usize = 2000;

/// How many bytes of typeset formulas the editor keeps at most: a formula
/// past it shows as written. Each glyph is an outline of its own, so a
/// document of long formulas would otherwise take gigabytes.
const MATH_SVG_BUDGET: usize = 64 * 1024 * 1024;

/// Reading the document's data files, which the backend does and holds for
/// this load of the page. One reading is on its way at a time: what
/// changed meanwhile is asked for after it.
#[derive(Debug, Default)]
struct DataFiles {
    /// The page's number, from the backend.
    page: Option<u64>,
    opening: bool,
    /// How fresh the files must be: raised when they may have changed.
    generation: u64,
    /// How many readings were asked for, and what the last was of.
    number: u64,
    asked: Option<DataWanted>,
    /// Whether the last one is on its way.
    reading: bool,
    /// Why the last one failed, said of all that draws a file.
    failed: Option<String>,
}

/// Which files to read, how fresh, and beside which document (the id of
/// its resource context).
#[derive(Clone, Debug, PartialEq, Eq)]
struct DataWanted {
    context: u64,
    generation: u64,
    paths: Vec<String>,
}

/// How many bytes of typeset formulas `math` holds.
fn math_bytes(math: &HashMap<MathKey, Res>) -> usize {
    math.values().map(|r| if let Res::Ready(svg) = r { svg.len() } else { 0 }).sum()
}

#[derive(Clone, Debug, PartialEq)]
enum Res<T = String> {
    Pending,
    Ready(T),
    /// Why it failed.
    Failed(String),
}

/// Formatting commands from the menu or shortcuts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Bold,
    Italic,
    Strike,
    Highlight,
    Subscript,
    Superscript,
    Code,
    Math,
    Link,
}

/// A rendered piece is reusable while everything it is rendered from is
/// the same: its kind, text, relation to the selection, which table of it
/// shows its source, block numbers, the errors in it (where in the piece, and
/// what they say), and its inputs.
type PieceKey = (u8, String, Option<(usize, usize)>, Option<usize>, Vec<String>, Vec<(usize, usize, String)>, Inputs);

/// What a piece is rendered from besides its own text: the data derived
/// from the whole text that it reads, by generation, and the resources.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
struct Inputs {
    /// What references, links and formulas anywhere read as.
    text: u64,
    /// The footnotes' text, for a piece referring to notes (else 0).
    notes: u64,
    /// The citations' reading, for a piece citing or listing (else 0).
    cites: u64,
    /// The resource context (its id).
    context: u64,
    /// How many resources (formulas, images) have arrived.
    arrived: u64,
}

/// A typeset formula: its source, whether displayed, the font the front
/// matter names, and the resource context that font is found in.
type MathKey = (String, bool, Option<String>, u64);

/// An image: the resource context, and its path.
type ImageKey = (u64, String);

pub struct Editor {
    root: HtmlElement,
    /// The document: its text, its history and what each revision means.
    session: Session,
    view: Vec<ViewBlock>,
    elems: Vec<Element>,
    /// Formulas typeset.
    math: HashMap<MathKey, Res>,
    /// The revision formulas were last let go for taking half the budget:
    /// once a revision, so the formulas shown, typeset again, can't make
    /// them be let go again.
    math_freed: Option<rinee_core::session::Version>,
    images: HashMap<ImageKey, Res<html::Image>>,
    /// The charts, plots and files' tables drawn.
    drawings: Drawings,
    data: DataFiles,
    /// The generations of the data rendered pieces read (its `context` is
    /// set when a piece is keyed).
    inputs: Inputs,
    /// Where the table that shows its source starts; the others are drawn.
    open: Option<usize>,
    /// Whether the selection is where loading put it: a file's table there
    /// shows its source only until it is drawn.
    just_loaded: bool,
    /// The cell a press was in, until the release: a drag to another
    /// selects cells.
    pressed_cell: Option<PressedCell>,
    /// Whether the press selects cells, or keeps those selected: until it is
    /// released, or back in its cell or out of the table, the browser's
    /// selection isn't read.
    holding_cells: bool,
    /// The text and the selection when a row or column was lifted to drag it.
    lifted: Option<(Version, Selection)>,
    /// Whether the page has cells marked as selected.
    cells_painted: std::cell::Cell<bool>,
    /// Rendered pieces by (kind, source text, selection key).
    piece_cache: HashMap<PieceKey, String>,
    /// The section last reported to the status listener.
    section: std::cell::Cell<Option<usize>>,
    /// The selected word count last reported to the status listener.
    selected_words: std::cell::Cell<usize>,
    completion: Option<Completion>,
    /// The documents (or, for an image, the pictures) under this one's
    /// folder, for an address being typed: the folder, whether pictures,
    /// and the files once listed. Dropped when no address is.
    nearby: Option<(String, PathKind, Option<Vec<String>>)>,
    saved_text: String,
    /// The state when an IME composition started: its text is committed,
    /// once, as a change of that state.
    composing: Option<State>,
    pointer_down: bool,
    /// The click pressed and not yet released, or the presses a completed
    /// one absorbs.
    clicks: Clicks,
    /// The last selection sync moved a position across hidden syntax, so
    /// the DOM caret must be put back where the buffer says.
    selection_resolved: bool,
    /// A navigation key was pressed: the selection change it brings
    /// scrolls to the caret, since re-rendering for it can lose WebKit's
    /// own scroll (⌘↑ to a heading left the view at the bottom).
    key_moved: bool,
    /// Whether an arrow alone moves it, past at most a line.
    arrowed: bool,
    /// The DOM selection as last read or set; a different one means a
    /// `selectionchange` is still on its way.
    dom_selection: std::cell::RefCell<Option<DomSelection>>,
    /// Whether typed brackets get their closer.
    pair_brackets: bool,
    /// What Ctrl+K last deleted, for Ctrl+Y.
    killed: String,
    /// The text last dragged from this editor, until the next press: in the
    /// app the window takes the drop, and reports it after the drag ends.
    /// The text being dragged out of this editor: where it starts and ends.
    dragging: Option<(Anchor, Anchor)>,
    on_status: Option<Rc<dyn Fn(Status)>>,
    search: Option<Search>,
    /// Receives image files pasted into the document.
    on_image_paste: Option<Rc<dyn Fn(Vec<web_sys::File>)>>,
    on_message: Option<Rc<dyn Fn(String)>>,
    on_drawn: Option<Rc<dyn Fn()>>,
    me: Weak<RefCell<Editor>>,
}

#[derive(Clone, Copy)]
struct PressedCell {
    /// Where its table starts.
    table: usize,
    slot: Slot,
    /// Whether something drawn in it took the press.
    claimed: bool,
}

pub type Handle = Rc<RefCell<Editor>>;

impl Editor {
    /// Takes over `root` as the editing surface.
    pub fn attach(root: HtmlElement) -> Handle {
        root.set_attribute("contenteditable", "true").ok();
        root.set_attribute("spellcheck", "false").ok();
        root.set_attribute("autocapitalize", "off").ok();
        root.set_attribute("translate", "no").ok();
        root.set_attribute("role", "textbox").ok();
        root.set_attribute("aria-multiline", "true").ok();
        root.set_attribute("aria-label", "Document").ok();
        root.set_inner_html("");
        let ed = Rc::new_cyclic(|me| {
            RefCell::new(Editor {
                root: root.clone(),
                session: Session::new(next_session(), String::new()),
                view: Vec::new(),
                elems: Vec::new(),
                math: HashMap::new(),
                math_freed: None,
                inputs: Inputs::default(),
                images: HashMap::new(),
                drawings: Drawings::default(),
                data: DataFiles::default(),
                open: None,
                just_loaded: false,
                pressed_cell: None,
                lifted: None,
                holding_cells: false,
                cells_painted: Default::default(),
                piece_cache: HashMap::new(),
                section: Default::default(),
                selected_words: Default::default(),
                completion: None,
                nearby: None,
                saved_text: String::new(),
                composing: None,
                pointer_down: false,
                clicks: Clicks::default(),
                selection_resolved: false,
                key_moved: false,
                arrowed: false,
                dom_selection: Default::default(),
                pair_brackets: true,
                killed: String::new(),
                dragging: None,
                on_status: None,
                search: None,
                on_image_paste: None,
                on_message: None,
                on_drawn: None,
                me: me.clone(),
            })
        });
        install_listeners(&ed);
        ed.borrow_mut().render();
        ed
    }

    /// `f` shows what a table's action did, or why it couldn't. Called while
    /// the editor is borrowed: it must not touch it.
    pub fn set_message_listener(&mut self, f: Rc<dyn Fn(String)>) {
        self.on_message = Some(f);
    }

    /// Pasting image files hands them to `f` instead of inserting text. It
    /// is called while the editor is borrowed, so it must defer its work.
    pub fn set_image_paste_listener(&mut self, f: Rc<dyn Fn(Vec<web_sys::File>)>) {
        self.on_image_paste = Some(f);
    }

    /// Links images (paths relative to the document) as figures at the caret.
    pub fn insert_images(&mut self, paths: &[String]) {
        if paths.is_empty() {
            return;
        }
        let link = |p: &String| format!("@img({})", rinee_core::rinc::args::quoted(p));
        let text = paths.iter().map(link).collect::<Vec<_>>().join("\n\n");
        self.apply(edit::insert_block(&self.state(), &text));
        self.after_edit();
    }

    /// [`go_to`](Self::go_to) `at`, if it is of the current text.
    pub fn go_to_anchor(&mut self, at: Anchor) {
        if let Some(pos) = self.state().resolve(at) {
            self.go_to(pos);
        }
    }

    /// Moves the caret to `pos` and scrolls its block to the top.
    pub fn go_to(&mut self, pos: usize) {
        self.reveal(Selection::caret(pos));
        self.render();
        self.focus();
        self.scroll_block_to_top(pos);
        self.notify();
    }

    /// Scrolls the block holding `pos` near the top of the view, as going
    /// to a place does.
    fn scroll_block_to_top(&self, pos: usize) {
        let i = self.view.partition_point(|b| b.span.start <= pos).saturating_sub(1);
        if let (Some(el), Some(scroller)) = (self.elems.get(i), self.root.parent_element()) {
            let top = el.get_bounding_client_rect().top() - scroller.get_bounding_client_rect().top();
            scroller.set_scroll_top(scroller.scroll_top() + top as i32 - 24);
        }
    }

    /// The document's diagnostics, an error for each image that couldn't
    /// be loaded, and what is wrong with data files, in source order.
    fn all_diagnostics(&self) -> Vec<rinee_core::Diagnostic> {
        let st = self.state();
        let mut out = st.snapshot().diagnostics().to_vec();
        let page = ChartPage::of(st.snapshot(), self.resources());
        let mut budget = Budget::default();
        rinee_core::rinc::ast::each_block(&st.analysis().document().blocks, &mut |b| match &b.kind {
            BlockKind::Figure(f) => {
                if let Some(Res::Failed(why)) = self.images.get(&(self.session.resources().id(), f.path.clone())) {
                    out.push(rinee_core::Diagnostic::error(b.span.clone(), why.clone()));
                }
            }
            // As the file it is drawn from was read; a plot's, as it was
            // sampled.
            BlockKind::Chart(_) | BlockKind::Plot(_) | BlockKind::Table(_) => {
                let Some(need) = page.need(st.text(), b) else { return };
                if let Some(drawing) = self.drawings.shown(&need) {
                    out.extend(drawing.wrong.iter().map(|d| {
                        let span = b.span.start + d.span.start..b.span.start + d.span.end;
                        rinee_core::Diagnostic { span, ..d.clone() }
                    }));
                    if let BlockKind::Table(t) = &b.kind {
                        out.extend(t.file().and_then(|file| budget.take(file, drawing.cost).err()));
                    }
                }
                let file = match &b.kind {
                    BlockKind::Chart(c) => Some((&c.path, &c.path_span)),
                    BlockKind::Table(t) => t.file().map(|f| (&f.path, &f.path_span)),
                    _ => None,
                };
                if let (Some((path, span)), Some(why)) = (file, &self.data.failed)
                    && rinee_core::diagnostics::data_is_readable(path)
                {
                    out.push(rinee_core::Diagnostic::error(span.clone(), why.clone()));
                }
            }
            _ => {}
        });
        rinee_core::diagnostics::sort(&mut out);
        out
    }

    /// Selects the first error or warning after the caret (the first of
    /// all after the last) and shows it; returns what is wrong there, with
    /// its line.
    pub fn next_diagnostic(&mut self) -> Option<String> {
        let caret = self.state().selection().range().start;
        let all = self.all_diagnostics();
        let d = all.iter().find(|d| d.span.start > caret).or(all.first())?.clone();
        self.go_to(d.span.start);
        self.select(d.span.start, d.span.end);
        self.notify();
        Some(rinee_core::diagnostics::describe(self.state().text(), &d))
    }

    /// This revision, to export or print; or, when it has errors, what
    /// to say instead, the first of them selected.
    pub fn exportable(&mut self) -> Result<State, String> {
        let st = self.state();
        let errors: Vec<_> = st.snapshot().diagnostics().iter().filter(|d| d.is_error()).collect();
        let Some(first) = errors.first() else { return Ok(st) };
        let (span, count) = (first.span.clone(), errors.len());
        let first = rinee_core::diagnostics::describe(st.text(), first);
        self.go_to(span.start);
        self.select(span.start, span.end);
        self.notify();
        Err(match count {
            1 => first,
            n => format!("{first} (and {} more errors)", n - 1),
        })
    }

    /// Puts the caret at a viewport point (where something was dropped).
    pub fn caret_to_point(&mut self, x: f64, y: f64) {
        if let Some(pos) = self.source_at_point(x, y) {
            self.set_selection(Selection::caret(self.placed(pos)));
        }
    }

    pub fn set_status_listener(&mut self, f: Rc<dyn Fn(Status)>) {
        self.on_status = Some(f);
        self.notify();
    }

    /// Replaces the document (new file or opened file).
    pub fn load(&mut self, text: &str, path: Option<String>) {
        // A new session: its revisions start again, under a new id. The
        // same file's resources are still found where they were.
        let old = self.state().snapshot().clone();
        let resources = self.session.resources().clone();
        self.session = Session::new(next_session(), text.to_owned());
        self.open = None;
        self.set_selection(Selection::caret(table_edit::first_place(&self.state())));
        self.just_loaded = true;
        self.published(&old, &self.state().snapshot().clone());
        self.saved_text = text.to_owned();
        if resources.path() == path.as_deref() {
            self.session.set_resources(resources);
        } else {
            self.moved(path);
        }
        self.render();
        self.root.set_scroll_top(0);
        if let Some(p) = self.root.parent_element() {
            p.set_scroll_top(0);
        }
        self.apply_selection();
        self.notify();
    }

    /// Replaces the whole text as one undoable edit.
    pub fn replace_text(&mut self, text: &str) {
        let st = self.state();
        self.apply(edit::replace(&st, 0..st.text().len(), text));
        self.session.break_undo_group();
        self.after_edit();
    }

    pub fn text(&self) -> String {
        self.state().text().to_owned()
    }

    pub fn path(&self) -> Option<&str> {
        self.session.resources().path()
    }

    /// Where the document's resources are found now.
    pub fn resources(&self) -> ResourceContext {
        self.session.resources().clone()
    }

    /// The document is now the file at `path`: its resources are found
    /// beside it, in a new context, and what was made from the old one is
    /// let go.
    fn moved(&mut self, path: Option<String>) {
        self.session.set_resources(ResourceContext::new(path));
        let id = self.session.resources().id();
        self.images.retain(|k, _| k.0 == id);
        self.math.retain(|k, _| k.3 == id);
        // Each is of the context it was asked in, and so is a reading on
        // its way: its answer isn't waited for.
        self.drawings = Drawings::default();
        (self.data.reading, self.data.failed) = (false, None);
    }

    /// The data files may have changed (the window is back in front): they
    /// are read again, and what they draw is drawn anew, each
    /// kept on screen until then.
    pub fn revisit_data(&mut self) {
        self.data.generation += 1;
        self.read_data();
    }

    pub fn is_dirty(&self) -> bool {
        self.state().text() != self.saved_text
    }

    /// Records that `text` (a snapshot of the buffer) was saved to `path`.
    pub fn mark_saved(&mut self, text: String, path: String) {
        if self.path() != Some(&path) {
            self.moved(Some(path));
        }
        self.saved_text = text;
        self.render();
        self.notify();
    }

    /// The document's file now has `path`: unsaved changes stay unsaved.
    pub fn renamed(&mut self, path: String) {
        self.moved(Some(path));
        self.render();
        self.notify();
    }

    pub fn selection_range(&self) -> (usize, usize) {
        let s = self.state().selection();
        (s.anchor, s.head)
    }

    /// Selects a source range and shows it.
    pub fn select(&mut self, anchor: usize, head: usize) {
        self.reveal(Selection::new(anchor, head));
        self.render();
        self.apply_selection();
    }

    pub fn focus(&self) {
        let _ = self.root.focus();
        self.apply_selection();
    }

    pub fn undo(&mut self) {
        self.step(Session::undo);
    }

    pub fn redo(&mut self) {
        self.step(Session::redo);
    }

    /// Undoes or redoes, as `step` does, and shows where that went, if
    /// anywhere.
    fn step(&mut self, step: impl FnOnce(&mut Session) -> Option<Committed>) {
        let was = self.file_drawing();
        if let Some(c) = step(&mut self.session) {
            self.published(&c.old, &c.new);
            self.update_open(Came::Moved);
            self.stand_in(was);
            self.after_edit();
        }
    }

    pub fn format(&mut self, f: Format) {
        self.sync_selection();
        // Text is formatted, not cells, here and below.
        if self.cells().is_some() {
            return;
        }
        let st = self.state();
        let e = match f {
            Format::Bold => edit::toggle_wrap(&st, "**", "**"),
            Format::Italic => edit::toggle_wrap(&st, "*", "*"),
            Format::Strike => edit::toggle_wrap(&st, "~~", "~~"),
            Format::Highlight => edit::toggle_wrap(&st, "==", "=="),
            Format::Subscript => edit::toggle_wrap(&st, "~", "~"),
            Format::Superscript => edit::toggle_wrap(&st, "^", "^"),
            Format::Code => self.empty_code(&st).unwrap_or_else(|| edit::toggle_wrap(&st, "`", "`")),
            Format::Math => edit::toggle_wrap(&st, "$", "$"),
            Format::Link => edit::link(&st),
        };
        let e = self.guarded(&st, e);
        self.apply(e);
        self.after_edit();
    }

    pub fn color(&mut self, color: Color, background: bool) {
        self.sync_selection();
        if self.cells().is_some() {
            return;
        }
        let st = self.state();
        let e = edit::color(&st, color, background);
        let e = self.guarded(&st, e);
        self.apply(e);
        self.after_edit();
    }

    pub fn heading(&mut self, level: u8) {
        self.sync_selection();
        // A cell has no lines to change, here and below.
        if self.in_table() {
            return;
        }
        self.apply(edit::set_heading(&self.state(), level));
        self.after_edit();
    }

    /// Increase (`up`) or Decrease Heading Level.
    pub fn shift_heading(&mut self, up: bool) {
        self.sync_selection();
        if self.in_table() {
            return;
        }
        self.apply_some(edit::shift_heading(&self.state(), up));
        self.after_edit();
    }

    /// Takes the styling off the selection, or the text at the caret.
    pub fn clear_formatting(&mut self) {
        self.sync_selection();
        if self.cells().is_some() {
            return;
        }
        let st = self.state();
        let e = edit::clear_formatting(&st);
        let e = self.guarded(&st, e);
        self.apply(e);
        self.after_edit();
    }

    /// Selects the caret's line, or adds the next one to whole lines.
    pub fn select_line(&mut self) {
        self.sync_selection();
        if self.select_rows() {
            return;
        }
        let r = edit::line_range(self.state().text(), self.state().selection());
        self.select(r.start, r.end);
    }

    /// Selects the word at the caret.
    pub fn select_word(&mut self) {
        self.sync_selection();
        if self.cells().is_some() {
            return;
        }
        if let Some(r) = edit::word_range(self.state().text(), self.state().selection().head) {
            self.select(r.start, r.end);
        }
    }

    /// Toggles `marker` on the lines the selection touches.
    pub fn line_marker(&mut self, marker: edit::LineMarker) {
        self.sync_selection();
        if self.in_table() {
            return;
        }
        self.apply(edit::toggle_line_marker(&self.state(), marker));
        self.after_edit();
    }

    /// Where the source `id` is declared.
    fn source_span(&mut self, id: &str) -> Option<std::ops::Range<usize>> {
        let listed = rinee_core::sources::listed(self.state().analysis(), &[]);
        listed.into_iter().find(|s| s.id == id).map(|s| s.span)
    }

    /// Declares a source as `declaration` writes it: in place of the
    /// source `id`'s declaration, or, without an id, after the other
    /// sources. One undoable edit, the caret kept where it was in the text;
    /// false if no source `id` is declared.
    pub fn set_source(&mut self, id: Option<&str>, declaration: &str) -> bool {
        self.sync_selection();
        let edit = match id {
            Some(id) => match self.source_span(id) {
                Some(span) => (span, declaration.to_owned()),
                None => return false,
            },
            None => {
                rinee_core::sources::insertion(self.state().text(), self.state().analysis().document(), declaration)
            }
        };
        self.apply_some(rinee_core::sources::apply(&self.state(), edit));
        self.render();
        self.notify();
        true
    }

    /// Removes the source `id`'s declaration, as one undoable edit.
    pub fn remove_source(&mut self, id: &str) {
        self.sync_selection();
        let Some(span) = self.source_span(id) else { return };
        let range = rinee_core::sources::removal(self.state().text(), span);
        self.apply_some(rinee_core::sources::apply(&self.state(), (range, String::new())));
        self.render();
        self.notify();
    }

    /// Selects the source `id`'s declaration and shows it.
    pub fn go_to_source(&mut self, id: &str) {
        let Some(span) = self.source_span(id) else { return };
        self.go_to(span.start);
        self.select(span.start, span.end);
    }

    /// Inserts the block template `name` (see `rinee_core::templates`)
    /// after the caret's block, with the caret inside it.
    pub fn insert_template(&mut self, name: &str) {
        let Some((text, sel)) = rinee_core::templates::template(name) else { return };
        self.sync_selection();
        self.apply(edit::insert_block_selecting(&self.state(), &text, sel));
        self.draw_inserted();
        self.after_edit();
        self.focus();
    }

    /// Turns bracket pairing while typing on or off.
    pub fn set_pair_brackets(&mut self, on: bool) {
        self.pair_brackets = on;
    }

    /// Turns the browser's spell checking of prose on or off.
    pub fn set_spellcheck(&self, on: bool) {
        self.root.set_attribute("spellcheck", if on { "true" } else { "false" }).ok();
    }

    /// Adds front matter dated `date`, or goes to the document's own.
    pub fn document_info(&mut self, date: &str) {
        self.sync_selection();
        self.apply(edit::document_info(&self.state(), date));
        self.after_edit();
        self.focus();
    }

    /// Moves the lines holding the selection up or down one line; in a
    /// table, its rows.
    pub fn move_lines(&mut self, up: bool) {
        self.sync_selection();
        if self.in_table() {
            self.command(Op::MoveRows { down: !up });
            return self.focus();
        }
        if self.apply_some(edit::move_lines(&self.state(), up)) {
            self.after_edit();
        }
        self.focus();
    }

    /// Moves the caret's section past the one before (`up`) or after it.
    pub fn move_section(&mut self, up: bool) -> bool {
        self.sync_selection();
        let moved = self.apply_some(edit::move_section(&self.state(), up));
        if moved {
            self.after_edit();
        }
        self.focus();
        moved
    }

    /// Moves the section headed at `from` to before the heading at `to`, or
    /// to the end (`None`).
    /// Moves the section whose heading starts at `from` to before the
    /// heading at `to`, or to the end; nothing if either is of an older text.
    pub fn move_section_to(&mut self, from: Anchor, to: Option<Anchor>) {
        let st = self.state();
        let to = match to {
            Some(to) => st.resolve(to),
            None => Some(st.text().len()),
        };
        let (Some(from), Some(to)) = (st.resolve(from), to) else { return };
        if self.apply_some(edit::move_section_to(&st, from, to)) {
            self.after_edit();
            self.focus();
        }
    }

    /// Adds a footnote at the caret and moves to its definition.
    pub fn insert_footnote(&mut self) {
        self.sync_selection();
        if self.cells().is_some() {
            return;
        }
        self.apply(edit::insert_footnote(&self.state()));
        self.after_edit();
        self.focus();
    }

    // ---- find and replace ----

    /// Starts or updates a search and selects the match nearest the caret.
    pub fn find(&mut self, query: &str, opts: FindOptions) {
        let from = self.state().selection().range().start;
        let matches = find::find_all(self.state().text(), query, opts);
        let current = find::nearest(&matches, from, false);
        self.search = Some(Search { query: query.to_owned(), opts, version: self.state().version(), matches, current });
        self.show_match();
    }

    /// Selects the next (or previous) match, wrapping around.
    pub fn find_step(&mut self, backwards: bool) {
        self.update_matches();
        let sel = self.state().selection().range();
        let Some(s) = &mut self.search else { return };
        s.current = find::nearest(&s.matches, if backwards { sel.start } else { sel.end }, backwards);
        self.show_match();
    }

    /// Replaces the selected match and selects the next one. When the
    /// selection is not on a match, only selects the next one.
    pub fn replace_match(&mut self, replacement: &str) {
        self.update_matches();
        let sel = self.state().selection().range();
        let Some(s) = &self.search else { return };
        let Some(range) = s.current.map(|i| s.matches[i].clone()) else { return };
        if range != sel {
            return self.find_step(false);
        }
        let replacement = find::expand(self.state().text(), range.clone(), &s.query, replacement, s.opts);
        self.apply(edit::replace(&self.state(), range.clone(), &replacement));
        self.session.break_undo_group();
        self.update_matches();
        if let Some(s) = &mut self.search {
            s.current = find::nearest(&s.matches, range.start + replacement.len(), false);
        }
        self.show_match();
    }

    /// Replaces every match; returns how many.
    pub fn replace_all(&mut self, replacement: &str) -> usize {
        let Some(s) = &self.search else { return 0 };
        let Some((e, n)) = find::replace_all(&self.state(), &s.query.clone(), replacement, s.opts) else { return 0 };
        self.apply(e);
        self.update_matches();
        self.render();
        self.notify();
        n
    }

    /// Ends the search, leaving the current match selected in the editor.
    pub fn close_find(&mut self) {
        self.search = None;
        self.paint_search();
        self.notify();
        self.focus();
    }

    /// Recomputes the matches after the text changed.
    fn update_matches(&mut self) {
        let st = self.state();
        let (version, from) = (st.version(), st.selection().range().start);
        let Some(s) = &mut self.search else { return };
        if s.version != version {
            s.matches = find::find_all(st.text(), &s.query, s.opts);
            s.current = find::nearest(&s.matches, from, false);
            s.version = version;
        }
    }

    /// Selects the current match (in the buffer: focus stays in the find
    /// bar) and scrolls it into view.
    fn show_match(&mut self) {
        if let Some(range) = self.search.as_ref().and_then(|s| Some(s.matches[s.current?].clone())) {
            self.reveal(Selection::new(range.start, range.end));
        }
        self.render();
        if let Some(range) = self.search.as_ref().and_then(|s| self.dom_range(s.matches[s.current?].clone())) {
            self.scroll_into_view(range.get_bounding_client_rect());
        }
        self.notify();
    }

    /// Highlights the matches, the current one apart.
    fn paint_search(&mut self) {
        self.update_matches();
        let all = js_sys::Array::new();
        let current = js_sys::Array::new();
        if let Some(s) = &self.search {
            let near = s.current.unwrap_or(0);
            let lo = near.saturating_sub(MAX_PAINTED_MATCHES / 2);
            for (i, m) in s.matches.iter().enumerate().skip(lo).take(MAX_PAINTED_MATCHES) {
                if let Some(r) = self.dom_range(m.clone()) {
                    if Some(i) == s.current {
                        current.push(&r)
                    } else {
                        all.push(&r)
                    };
                }
            }
        }
        dom::set_highlight("find", &all);
        dom::set_highlight("find-current", &current);
    }

    /// A DOM range covering a source range.
    fn dom_range(&self, range: std::ops::Range<usize>) -> Option<web_sys::Range> {
        let (a, b) = (self.dom_point(range.start)?, self.dom_point(range.end)?);
        let r = web_sys::window()?.document()?.create_range().ok()?;
        r.set_start(&a.0, a.1).ok()?;
        r.set_end(&b.0, b.1).ok()?;
        Some(r)
    }

    /// The outline entry of the section the caret is in.
    fn section(&self, outline: &[outline::Entry]) -> Option<usize> {
        outline::current(outline, self.state().selection().head)
    }

    /// Words a reader sees in the selection, its markup left out.
    fn selected_word_count(&self) -> usize {
        let range = self.state().selection().range();
        if range.is_empty() {
            return 0;
        }
        let part = rinee_core::rinc::analyze(&self.state().text()[range]);
        rinee_core::readable::word_count(&rinee_core::readable::text(part.document()))
    }

    /// Tells the listener when the caret moved into another section or the
    /// selection's word count changed.
    fn notify_selection(&mut self) {
        let outline = self.state().snapshot().presentation().outline.clone();
        if self.section(&outline) != self.section.get() || self.selected_word_count() != self.selected_words.get() {
            self.notify();
        }
    }

    fn notify(&self) {
        let st = self.state();
        if let Some(f) = &self.on_status {
            // As a reader counts them: without the markup.
            let text = rinee_core::readable::text(st.analysis().document());
            let outline = st.snapshot().presentation().outline.clone();
            let section = self.section(&outline);
            self.section.set(section);
            let selected_words = self.selected_word_count();
            self.selected_words.set(selected_words);
            let completion = self.completion.as_ref().map(|c| CompletionStatus {
                items: c.items.iter().map(|o| (o.label.clone(), o.detail.clone())).collect(),
                selected: c.selected,
            });
            let diagnostics = self.all_diagnostics();
            let errors = diagnostics.iter().filter(|d| d.is_error()).count();
            f(Status {
                sources: rinee_core::sources::listed(st.analysis(), st.snapshot().diagnostics()),
                errors,
                warnings: diagnostics.len() - errors,
                completion,
                selected_words,
                outline: outline
                    .iter()
                    .map(|e| Heading {
                        level: e.level,
                        title: e.title.clone(),
                        number: e.number.clone(),
                        start: st.anchor(e.start),
                        text_start: st.anchor(e.text_start),
                    })
                    .collect(),
                section,
                words: rinee_core::readable::word_count(&text),
                chars: text.chars().filter(|&c| c != '\n').count(),
                dirty: self.is_dirty(),
                path: self.path().map(str::to_owned),
                find: self
                    .search
                    .as_ref()
                    .map_or_else(FindStatus::default, |s| FindStatus { current: s.current, total: s.matches.len() }),
            });
        }
    }

    // ---- rendering ----

    /// The current snapshot and selection.
    pub fn state(&self) -> State {
        self.session.state()
    }

    /// Commits what an operation made; whether the text changed.
    fn apply(&mut self, e: Edit) -> bool {
        self.commit(e.change, e.kind).unwrap_or_else(|why| {
            // An operation's edit is made from the current state: a
            // rejection is a bug, and nothing changed.
            web_sys::console::error_1(&format!("edit not applied: {why:?}").into());
            false
        })
    }

    /// Commits `change`; whether the text changed.
    fn commit(&mut self, change: Change, kind: EditKind) -> Result<bool, Rejected> {
        let in_cell = self.cell().is_some();
        let c = self.session.commit(change, kind)?;
        let changed = self.published(&c.old, &c.new);
        self.update_open(match (changed, in_cell) {
            (false, _) => Came::Moved,
            (true, true) => Came::EditedInCell,
            (true, false) => Came::EditedOutside,
        });
        Ok(changed)
    }

    /// Enter, or Shift+Enter with `soft`; with pairing on, Enter after a
    /// block's opener left open adds its closer.
    fn newline(&mut self, soft: bool) {
        let closed = !soft && self.pair_brackets && self.apply_some(edit::close_block(&self.state()));
        if !closed {
            self.apply(edit::newline(&self.state(), soft));
        }
    }

    /// [`apply`](Self::apply)s `e`, if there is one; whether there was.
    fn apply_some(&mut self, e: Option<Edit>) -> bool {
        e.map(|e| self.apply(e)).is_some()
    }

    /// After `new` replaced `old`: drops the rendered pieces and formulas
    /// the change made stale. Whether the text changed.
    fn published(&mut self, old: &Arc<Snapshot>, new: &Arc<Snapshot>) -> bool {
        if Arc::ptr_eq(old, new) {
            return false;
        }
        let (was, is) = (&old.presentation().numbering, &new.presentation().numbering);
        // What references read as may have changed anywhere. (Block
        // numbers are part of each piece's cache key.)
        let (n, o) = (&is.footnotes, &was.footnotes);
        let renumbered = n.len() != o.len() || n.iter().any(|(k, v)| o.get(k).map(|o| o.0) != Some(v.0));
        // A heading renamed anywhere changes which links reach one,
        // formulas are set in the font the front matter names, figures
        // are sized in its `em`, and charts drawn on its paper.
        if is.targets != was.targets
            || renumbered
            || outline::anchor_names(new.analysis()) != outline::anchor_names(old.analysis())
            || math_font(new) != math_font(old)
            || em(new) != em(old)
            || paper(new) != paper(old)
        {
            self.inputs.text += 1;
        } else if is.footnotes != was.footnotes {
            // Only a note's text changed: what refers to notes.
            self.inputs.notes += 1;
        }
        // A citation added or removed renumbers others anywhere.
        if new.presentation().bibliography.reading() != old.presentation().bibliography.reading() {
            self.inputs.cites += 1;
        }
        true
    }

    /// Re-renders the view; returns whether DOM nodes were replaced (which
    /// invalidates the DOM selection).
    fn render(&mut self) -> bool {
        // Before what is wrong is collected, which is of what shows. A chart
        // taken out may be the last its file's others waited for.
        if self.drawings.settle(&self.needs()) {
            self.inputs.arrived += 1;
        }
        self.settle_cells();
        let st = self.state();
        let presentation = st.snapshot().presentation();
        let errors: Vec<rinee_core::Diagnostic> =
            self.all_diagnostics().into_iter().filter(rinee_core::Diagnostic::is_error).collect();
        let context = self.session.resources().id();
        let lookup = Lookup {
            errors: &errors,
            math: &self.math,
            math_font: math_font(st.snapshot()),
            context,
            images: &self.images,
            numbering: &presentation.numbering,
            bibliography: &presentation.bibliography,
            missing_math: Default::default(),
            missing_images: Default::default(),
            drawings: &self.drawings,
            chart_page: ChartPage::of(st.snapshot(), self.resources()),
            missing_charts: Default::default(),
            semantics: st.analysis().semantics(),
            anchors: Default::default(),
            open: self.open,
        };
        let text = st.text();
        // Cells selected are drawn as with the caret elsewhere.
        let sel = if st.selection().cells.is_some() { usize::MAX..usize::MAX } else { st.selection().range() };
        let pieces = html::layout(text, st.analysis().document());
        // A piece renders the same as long as its text and its relation to
        // the selection are the same: reuse those, render the rest.
        let mut cache = HashMap::with_capacity(pieces.len());
        let mut new_view = Vec::with_capacity(pieces.len());
        for piece in &pieces {
            let kind = match piece.kind {
                html::PieceKind::FrontMatter => 0u8,
                html::PieceKind::Block(_) => 1,
                html::PieceKind::Blank => 2,
            };
            let numbers: Vec<String> =
                presentation.numbering.blocks.range(piece.span.clone()).map(|(_, n)| n.clone()).collect();
            // The errors are sorted by where they start.
            let first = errors.partition_point(|d| d.span.start < piece.span.start);
            let errors_in = errors[first..]
                .iter()
                .take_while(|d| d.span.start < piece.span.end)
                .filter(|d| d.span.end <= piece.span.end)
                .map(|d| (d.span.start - piece.span.start, d.span.end - piece.span.start, d.to_string()))
                .collect();
            let source = &text[piece.span.clone()];
            let inputs = Inputs {
                notes: if source.contains("[^") { self.inputs.notes } else { 0 },
                cites: if source.contains("@cite(") || source.contains("@references(") { self.inputs.cites } else { 0 },
                context,
                ..self.inputs
            };
            let open = self.open.filter(|at| piece.span.contains(at)).map(|at| at - piece.span.start);
            let key = (kind, source.to_owned(), html::selection_key(piece, &sel), open, numbers, errors_in, inputs);
            let html = match self.piece_cache.remove(&key) {
                Some(h) => h,
                None => html::render_piece(text, st.analysis().document(), piece, sel.clone(), &lookup),
            };
            cache.insert(key, html.clone());
            new_view.push(ViewBlock { span: piece.span.clone(), html });
        }
        self.piece_cache = cache;
        let missing_math = lookup.missing_math.into_inner();
        let missing_images = lookup.missing_images.into_inner();
        let mut charts = lookup.missing_charts.into_inner();
        // Those with something wrong show their source, not asking to be
        // drawn: every chart asked for before is asked for again.
        charts.extend(self.needs().into_iter().filter(|n| self.drawings.knows(n)));

        let changed = self.patch_view(new_view);
        // An empty document shows a placeholder.
        let _ = self.root.toggle_attribute_with_force("data-empty", st.text().is_empty());
        self.fetch(missing_math, missing_images);
        self.fetch_charts(charts);
        self.read_data();
        self.paint_search();
        self.paint_cells();
        self.drawn();
        changed
    }

    /// Shows `new_view` in place of the view shown, leaving in the DOM the
    /// blocks the two share at their start and end; returns whether DOM
    /// nodes were replaced.
    fn patch_view(&mut self, new_view: Vec<ViewBlock>) -> bool {
        // WebKit lays out a new block holding a size container (a figure)
        // in steps, and clamps the scroll to the part laid out so far: the
        // view is put back where it was (#130).
        let scroller = self.root.parent_element();
        let top = scroller.as_ref().map(Element::scroll_top);
        let old = &self.view;
        let mut prefix = 0;
        while prefix < old.len() && prefix < new_view.len() && old[prefix].html == new_view[prefix].html {
            prefix += 1;
        }
        let mut suffix = 0;
        while suffix < old.len() - prefix
            && suffix < new_view.len() - prefix
            && old[old.len() - 1 - suffix].html == new_view[new_view.len() - 1 - suffix].html
        {
            suffix += 1;
        }
        let old_mid = prefix..old.len() - suffix;
        let new_mid = prefix..new_view.len() - suffix;
        let mut replaced = false;
        if old_mid.len() == new_mid.len() {
            // Same blocks: patch those that only changed which nodes are
            // active, so the DOM selection (and its goal column) survives.
            for k in 0..old_mid.len() {
                let (o, n) = (&old[old_mid.start + k], &new_view[new_mid.start + k]);
                if o.html == n.html {
                    continue;
                }
                if strip_active(&o.html) == strip_active(&n.html) {
                    patch_classes(&self.elems[old_mid.start + k], &n.html);
                } else if patch_cells(&self.elems[old_mid.start + k], &o.html, &n.html) {
                    replaced = true;
                } else {
                    let el = create_blocks(&n.html).into_iter().next();
                    if let Some(el) = el {
                        let _ = self.elems[old_mid.start + k].replace_with_with_node_1(&el);
                        self.elems[old_mid.start + k] = el;
                    }
                    replaced = true;
                }
            }
        } else {
            for el in self.elems.drain(old_mid.clone()) {
                el.remove();
            }
            let html: String = new_view[new_mid.clone()].iter().map(|b| b.html.as_str()).collect();
            let created = create_blocks(&html);
            let reference: Option<Node> = self.elems.get(prefix).map(|e| e.clone().into());
            for el in &created {
                let _ = self.root.insert_before(el, reference.as_ref());
            }
            self.elems.splice(prefix..prefix, created);
            replaced = true;
        }
        self.view = new_view;
        if let (Some(scroller), Some(top)) = (scroller, top) {
            scroller.set_scroll_top(top);
        }
        replaced
    }

    /// Requests the formulas and images the view is waiting for. Each
    /// result is kept under its own key, and only if its context is still
    /// the document's: one found beside where the document no longer is
    /// is let go.
    fn fetch(&mut self, math: Vec<(MathKey, Standalone)>, images: Vec<ImageKey>) {
        if !tauri::available() {
            return;
        }
        // Mostly formulas typed on the way to the ones shown now; past half
        // the budget, letting them go makes room for new ones.
        let version = self.state().version();
        let crowded = math_bytes(&self.math) > MATH_SVG_BUDGET / 2 && self.math_freed != Some(version);
        if crowded {
            self.math_freed = Some(version);
        }
        if self.math.len() + math.len() > MATH_CACHE_LIMIT || crowded {
            self.math.retain(|_, r| matches!(r, Res::Pending));
        }
        let path = self.path().map(str::to_owned);
        for (key, formula) in math {
            if self.math.contains_key(&key) {
                continue;
            }
            self.math.insert(key.clone(), Res::Pending);
            let me = self.me.clone();
            let request =
                FormulaRequest { context: self.resources(), font: key.2.clone(), formula: formula.encode() }.encode();
            wasm_bindgen_futures::spawn_local(async move {
                let r: Result<Option<String>, String> = tauri::invoke_bytes("render_math", &request).await;
                if let Some(ed) = me.upgrade() {
                    let mut ed = ed.borrow_mut();
                    if key.3 != ed.session.resources().id() {
                        return;
                    }
                    // One the PDF sets as written shows as its source, as
                    // does one past the budget.
                    let room = MATH_SVG_BUDGET.saturating_sub(math_bytes(&ed.math));
                    let typeset = r.ok().flatten().filter(|svg| svg.len() <= room);
                    let shown = typeset.is_some();
                    ed.math.insert(key, typeset.map_or_else(|| Res::Failed(String::new()), Res::Ready));
                    if shown {
                        ed.refresh();
                    }
                }
            });
        }
        for key in images {
            if self.images.contains_key(&key) {
                continue;
            }
            self.images.insert(key.clone(), Res::Pending);
            let me = self.me.clone();
            let doc_path = path.clone();
            wasm_bindgen_futures::spawn_local(async move {
                #[derive(Serialize)]
                #[serde(rename_all = "camelCase")]
                struct Args<'a> {
                    doc_path: Option<&'a str>,
                    path: &'a str,
                }
                /// What the backend shows of an image.
                #[derive(Deserialize)]
                struct Shown {
                    src: String,
                    size: Option<(u32, u32)>,
                }
                let r: Result<Shown, String> =
                    tauri::invoke("image_src", &Args { doc_path: doc_path.as_deref(), path: &key.1 }).await;
                let r = r.map(|Shown { src, size }| html::Image { src, size });
                if let Some(ed) = me.upgrade() {
                    let mut ed = ed.borrow_mut();
                    if key.0 != ed.session.resources().id() {
                        return;
                    }
                    let failed = r.is_err();
                    ed.images.insert(key, r.map_or_else(Res::Failed, Res::Ready));
                    ed.refresh();
                    if failed {
                        // One more error to count.
                        ed.notify();
                    }
                }
            });
        }
    }

    /// Asks the backend to read the data files the document draws from, if
    /// they aren't as last asked for: other files, or fresher, or beside
    /// another document. Waits for a reading on its way.
    fn read_data(&mut self) {
        if !tauri::available() || self.data.opening || self.data.reading {
            return;
        }
        let context = self.resources();
        let paths = rinee_core::csv::paths(self.state().analysis().document());
        let wanted = DataWanted { context: context.id(), generation: self.data.generation, paths };
        let nothing = |w: &DataWanted| w.paths.is_empty();
        if self.data.asked.as_ref().map_or(self.data.page.is_some() && nothing(&wanted), |asked| {
            *asked == wanted || nothing(asked) && nothing(&wanted)
        }) {
            return;
        }
        let me = self.me.clone();
        let Some(page) = self.data.page else {
            self.data.opening = true;
            wasm_bindgen_futures::spawn_local(async move {
                let page = tauri::invoke("open_data", &()).await;
                let Some(ed) = me.upgrade() else { return };
                let mut ed = ed.borrow_mut();
                ed.data.opening = false;
                match page {
                    Ok(page) => ed.data.page = Some(page),
                    // Tried again when the files wanted change.
                    Err(why) => ed.data_failed(wanted, why),
                }
                ed.read_data();
            });
            return;
        };
        self.data.number += 1;
        let number = self.data.number;
        let request = DataRequest { page, number, generation: wanted.generation, context, paths: wanted.paths.clone() };
        self.data.reading = true;
        self.data.asked = Some(wanted.clone());
        wasm_bindgen_futures::spawn_local(async move {
            let read: Result<Option<Vec<u64>>, String> =
                tauri::invoke_bytes("read_data_files", &request.encode()).await;
            let Some(ed) = me.upgrade() else { return };
            let mut ed = ed.borrow_mut();
            // Another document's.
            if ed.data.number != number || ed.session.resources().id() != wanted.context {
                return;
            }
            ed.data.reading = false;
            match read {
                Ok(Some(versions)) => {
                    let was_failed = ed.data.failed.take().is_some();
                    ed.drawings.hold(wanted.paths.into_iter().zip(versions));
                    ed.refresh();
                    if was_failed {
                        ed.notify();
                    }
                }
                // Not the page's latest, which it is: the backend no longer
                // knows the page.
                Ok(None) => {
                    ed.data.page = None;
                    ed.data_failed(wanted, "the document's data files couldn't be read".to_owned());
                }
                Err(why) => ed.data_failed(wanted, why),
            }
            // What changed meanwhile.
            ed.read_data();
        });
    }

    /// Notes that `wanted` couldn't be read: said of the charts until the
    /// next reading.
    fn data_failed(&mut self, wanted: DataWanted, why: String) {
        self.data.asked = Some(wanted);
        self.data.failed = Some(why);
        self.refresh();
        self.notify();
    }

    /// Asks the backend to draw `charts` from the versions of their files
    /// it holds, those not asked for already.
    fn fetch_charts(&mut self, charts: Vec<Need>) {
        if !tauri::available() || charts.is_empty() {
            return;
        }
        let current = self.needs();
        for need in charts {
            let Some(version) = self.drawings.to_ask(&need) else { continue };
            // Only a plot is drawn before the page has a number.
            let page = self.data.page.unwrap_or_default();
            self.drawings.asked(&need, version, &current);
            let me = self.me.clone();
            wasm_bindgen_futures::spawn_local(async move {
                /// What the backend says of a chart.
                #[derive(Deserialize)]
                struct Drawn {
                    html: Option<String>,
                    errors: Vec<Wrong>,
                    #[serde(default)]
                    warnings: Vec<Wrong>,
                    #[serde(default)]
                    cells: usize,
                    #[serde(default)]
                    text: usize,
                    #[serde(default)]
                    columns: Vec<String>,
                }
                #[derive(Deserialize)]
                struct Wrong {
                    start: usize,
                    end: usize,
                    message: String,
                    help: Option<String>,
                }
                let request = DrawRequest::encode(page, version, &need.request);
                let r: Result<Option<Drawn>, String> = tauri::invoke_bytes("render_chart", &request).await;
                let Some(ed) = me.upgrade() else { return };
                let mut ed = ed.borrow_mut();
                let drawing = match r {
                    Ok(None) => None,
                    Ok(Some(Drawn { html, errors, warnings, cells, text, columns })) => {
                        let said = |w: Wrong, error: bool| {
                            let d = match error {
                                true => rinee_core::Diagnostic::error(w.start..w.end, w.message),
                                false => rinee_core::Diagnostic::warning(w.start..w.end, w.message),
                            };
                            match w.help {
                                Some(help) => d.help(help),
                                None => d,
                            }
                        };
                        let errors = errors.into_iter().map(|w| said(w, true));
                        let wrong = errors.chain(warnings.into_iter().map(|w| said(w, false))).collect();
                        Some(Drawing { html, wrong, cost: Cost { cells, text }, columns })
                    }
                    // Said of the whole chart: its opener.
                    Err(why) => {
                        let wrong = vec![rinee_core::Diagnostic::error(0.."@chart".len(), why)];
                        Some(Drawing { wrong, ..Drawing::default() })
                    }
                };
                // Past the budget it shows as written until its file is
                // read again; a plot, which reads none, until it changes,
                // not sampled over and over.
                let current = ed.needs();
                let before = ed.all_diagnostics();
                ed.drawings.answer(&need.request, version, drawing, &current);
                // Rendering settles which version shows.
                ed.refresh();
                if ed.all_diagnostics() != before {
                    // Errors to count again.
                    ed.notify();
                }
            });
        }
    }

    /// What draws the charts, plots and files' tables the document holds now.
    fn needs(&self) -> Vec<Need> {
        let st = self.state();
        let page = ChartPage::of(st.snapshot(), self.resources());
        let mut out = Vec::new();
        rinee_core::rinc::ast::each_block(&st.analysis().document().blocks, &mut |b| {
            out.extend(page.need(st.text(), b))
        });
        out
    }

    /// Re-renders after a resource arrived, keeping the caret.
    fn refresh(&mut self) {
        // Pieces showing the resource were rendered without it.
        self.inputs.arrived += 1;
        if self.composing.is_some() {
            return;
        }
        if self.render() && self.has_focus() {
            self.apply_selection();
        }
    }

    fn has_focus(&self) -> bool {
        let doc = web_sys::window().unwrap().document().unwrap();
        let root: &Element = self.root.as_ref();
        doc.active_element().is_some_and(|a| &a == root)
    }

    // ---- selection ----

    /// Reads the DOM selection into the buffer; false if it is elsewhere.
    fn sync_selection(&mut self) -> bool {
        let Some(sel) = web_sys::window().unwrap().get_selection().ok().flatten() else { return false };
        if sel.range_count() == 0 {
            return false;
        }
        // Cells stay selected while the page's selection is the one they
        // gave it.
        let held = self.cells().is_some() && (self.holding_cells || dom_selection() == *self.dom_selection.borrow());
        if held {
            self.selection_resolved = false;
            return true;
        }
        let (Some(an), Some(fo)) = (sel.anchor_node(), sel.focus_node()) else { return false };
        let (starts, root) = self.map();
        let map = dom::Map { root, blocks: &self.elems, starts: &starts };
        let (Some(a), Some(h)) = (map.to_source(&an, sel.anchor_offset()), map.to_source(&fo, sel.focus_offset()))
        else {
            return false;
        };
        // Next to hidden syntax, one DOM position stands for several source
        // positions: keep the one on the side the caret came from.
        let prev = self.state().selection();
        let resolve = |node: &Node, pos: usize, prev: usize| {
            let (lo, hi) = map.hidden_extent(node, pos);
            if prev >= hi {
                hi
            } else if prev <= lo {
                lo
            } else {
                pos
            }
        };
        let mut rh = resolve(&fo, h, prev.head);
        // A collapsed caret must stay collapsed whatever each end resolves to.
        let mut ra = if sel.is_collapsed() { rh } else { resolve(&an, a, prev.anchor) };
        // A selection of everything visible takes the syntax hidden at
        // either end too: Select All starts after a hidden "## " and ends
        // before a hidden "**". Blank lines beyond count as nothing.
        if !sel.is_collapsed() {
            let st = self.state();
            let text = st.text();
            let ((s_node, s_pos), (e_node, e_pos)) = if ra <= rh { ((&an, a), (&fo, h)) } else { ((&fo, h), (&an, a)) };
            let lo = map.hidden_extent(s_node, s_pos).0;
            let hi = map.hidden_extent(e_node, e_pos).1;
            let blank = |t: Option<&str>| t.is_some_and(|t| t.trim().is_empty());
            if blank(text.get(..lo)) && blank(text.get(hi..)) {
                (ra, rh) = if ra <= rh { (0, text.len()) } else { (text.len(), 0) };
            }
        }
        self.set_selection(Selection::new(self.placed(ra), self.placed(rh)));
        let sel = self.state().selection();
        self.selection_resolved = (sel.anchor, sel.head) != (a, h);
        self.dom_selection.replace(dom_selection());
        true
    }

    fn map(&self) -> (Vec<usize>, &Element) {
        (self.view.iter().map(|b| b.span.start).collect(), self.root.as_ref())
    }

    fn dom_point(&self, pos: usize) -> Option<(Node, u32)> {
        let i = self.view.partition_point(|b| b.span.start <= pos).saturating_sub(1);
        let block = self.elems.get(i)?;
        let start = self.view.get(i)?.span.start;
        let point = dom::to_dom(block, start, pos.max(start)).or_else(|| dom::to_dom(block, start, start))?;
        Some(match point {
            dom::Point::In(node, off) => (node, off),
            dom::Point::Before(el) => {
                let parent = el.parent_node()?;
                (parent.clone(), index_in_parent(&parent, el.as_ref()))
            }
            dom::Point::After(el) => {
                let parent = el.parent_node()?;
                (parent.clone(), index_in_parent(&parent, el.as_ref()) + 1)
            }
        })
    }

    /// Puts the DOM selection where the buffer selection is.
    fn apply_selection(&self) {
        let sel = self.state().selection();
        let point = |pos| self.dom_point(self.placed(pos));
        let points = self.active_points().or_else(|| Some((point(sel.anchor)?, point(sel.head)?)));
        let Some((a, h)) = points else { return };
        if let Some(s) = web_sys::window().unwrap().get_selection().ok().flatten() {
            let _ = s.set_base_and_extent(&a.0, a.1, &h.0, h.1);
        }
        self.dom_selection.replace(dom_selection());
    }

    fn scroll_to_caret(&self) {
        if let Some(rect) = self.show_cell().or_else(caret_rect) {
            self.scroll_into_view(rect);
        }
    }

    // ---- reference completion ----

    /// Offers labels when the caret ends a reference being typed, headings
    /// when it ends a `#` link, and emoji when it ends a `:shortcode`.
    fn update_completion(&mut self) {
        let st = self.state();
        let sel = st.selection();
        // A link's path being typed: list the documents nearby, once.
        let typed = sel.is_empty().then(|| edit::path_prefix(st.analysis(), sel.head)).flatten();
        let dir = self.path().and_then(|p| p.rsplit_once(['/', '\\'])).map(|(d, _)| d.to_owned());
        match (dir, typed) {
            (Some(dir), Some((_, kind))) => self.fetch_nearby(dir, kind),
            _ => self.nearby = None,
        }
        if !sel.is_empty() || sel.cells.is_some() {
            self.completion = None;
            return;
        }
        let found = match rinla::complete(st.analysis(), sel.head) {
            // A place in Rin: what Rin accepts there, or nothing.
            Ok(Some(c)) => {
                let targets = &st.snapshot().presentation().numbering.targets;
                let items = (c.items.into_iter())
                    .map(|i| Offer {
                        // A label reads as references to it do: "Table 2".
                        detail: match i.kind {
                            rinla::Kind::Label => targets.get(&i.label).map_or(i.detail, |t| t.text.clone()),
                            _ => i.detail,
                        },
                        label: i.label,
                        insert: i.insert,
                        caret: i.caret,
                    })
                    .collect();
                Some((c.range, items))
            }
            Ok(None) => self.own_completion(&st),
            Err(e) => {
                web_sys::console::error_1(&format!("completion at a caret outside the text: {e:?}").into());
                None
            }
        };
        self.completion = found.filter(|(_, items): &(_, Vec<Offer>)| !items.is_empty()).map(|(range, items)| {
            let kept = self.completion.as_ref().filter(|c| c.range.start == range.start).map_or(0, |c| c.selected);
            let selected = kept.min(items.len() - 1);
            Completion { state: st.clone(), range, caret: sel.head, items, selected }
        });
    }

    /// Rinee's own completion, where Rin has none: an address's path, a
    /// code block's language, an emoji's shortcode. Nothing once what is
    /// typed is complete.
    fn own_completion(&self, st: &State) -> Option<(std::ops::Range<usize>, Vec<Offer>)> {
        let (text, caret) = (st.text(), st.selection().head);
        let found = edit::path_prefix(st.analysis(), caret)
            .and_then(|(r, kind)| {
                let (dir, listed, Some(paths)) = self.nearby.as_ref()? else { return None };
                if *listed != kind {
                    return None;
                }
                let others: Vec<String> = paths.iter().filter(|p| Some(p.as_str()) != self.path()).cloned().collect();
                let quoted = kind != PathKind::Document;
                let suggest = if quoted {
                    rinee_core::quick_open::quoted_suggestions
                } else {
                    rinee_core::quick_open::link_suggestions
                };
                // A path taken in its string replaces the rest of it, or
                // closes it.
                let (range, close) = match quoted.then(|| edit::string_close(text, r.end)) {
                    Some(Some(q)) => (r.start..q, false),
                    Some(None) => (r.clone(), true),
                    None => (r.clone(), false),
                };
                let offer = |item| {
                    let mut o = Offer::plain(item);
                    if close {
                        o.insert.push('"');
                        o.caret += 1;
                    }
                    o
                };
                Some((range, suggest(&text[r], &others, dir).into_iter().map(offer).collect()))
            })
            .or_else(|| {
                let r = edit::code_language_prefix(st.analysis(), caret)?;
                Some((
                    r.clone(),
                    rinee_core::highlight::language_suggestions(&text[r]).into_iter().map(Offer::plain).collect(),
                ))
            })
            .or_else(|| {
                // Replaced, colon and all, by the emoji itself.
                let r = edit::emoji_prefix(st.analysis(), caret)?;
                Some((
                    r.clone(),
                    rinee_core::emoji::suggestions(&text[r.start + 1..r.end]).into_iter().map(Offer::plain).collect(),
                ))
            })?;
        let (range, items): (_, Vec<Offer>) = found;
        if items.iter().any(|o| o.label == text[range.clone()]) {
            return None;
        }
        Some((range, items))
    }

    /// Lists the files of `kind` under `dir` for path completion, unless
    /// listed (or being listed) already.
    fn fetch_nearby(&mut self, dir: String, kind: PathKind) {
        if !tauri::available() || self.nearby.as_ref().is_some_and(|(d, k, _)| *d == dir && *k == kind) {
            return;
        }
        self.nearby = Some((dir.clone(), kind, None));
        let me = self.me.clone();
        wasm_bindgen_futures::spawn_local(async move {
            #[derive(Serialize)]
            struct Args<'a> {
                dir: &'a str,
            }
            let command = match kind {
                PathKind::Document => "documents_under",
                PathKind::Image => "images_under",
                PathKind::Data => "data_under",
            };
            let paths: Vec<String> = tauri::invoke(command, &Args { dir: &dir }).await.unwrap_or_default();
            if let Some(ed) = me.upgrade() {
                let mut ed = ed.borrow_mut();
                // Still wanted: the address is still being typed.
                if ed.nearby.as_ref().is_some_and(|(d, k, _)| *d == dir && *k == kind) {
                    ed.nearby = Some((dir, kind, Some(paths)));
                    ed.update_completion();
                    ed.notify();
                }
            }
        });
    }

    /// Writes suggestion `i` of the open completion, as a change of the
    /// state it was offered for; then offers what may follow (the sources,
    /// after `@cite(`).
    pub fn accept_completion(&mut self, i: usize) {
        let Some(c) = self.completion.take() else { return };
        let Some(offer) = c.items.get(i) else { return };
        let edit = Replace { range: c.range.clone(), text: offer.insert.clone() };
        let after = Selection::caret(c.range.start + offer.caret);
        let Ok(change) = Change::at(&c.state, vec![edit], after) else {
            web_sys::console::error_1(&"completion out of its text".into());
            return;
        };
        let e = self.guarded(&c.state, Edit { change, kind: EditKind::Other });
        match self.commit(e.change, e.kind) {
            Ok(_) => {}
            // The text changed since these were offered: offer again.
            Err(Rejected::Stale) => {
                self.update_completion();
                self.notify();
                return;
            }
            Err(why) => {
                web_sys::console::error_1(&format!("completion not applied: {why:?}").into());
                return;
            }
        }
        self.render();
        self.apply_selection();
        self.update_completion();
        self.notify();
        self.focus();
    }

    fn close_completion(&mut self) {
        if self.completion.take().is_some() {
            self.notify();
        }
    }

    /// Keys for an open completion; true when handled.
    fn completion_key(&mut self, e: &KeyboardEvent) -> bool {
        let Some(c) = &mut self.completion else { return false };
        let n = c.items.len();
        match e.key().as_str() {
            "ArrowDown" => c.selected = (c.selected + 1) % n,
            "ArrowUp" => c.selected = (c.selected + n - 1) % n,
            // ⌘Enter acts on what the caret is in instead.
            "Enter" if e.meta_key() || e.ctrl_key() => return false,
            "Enter" | "Tab" => {
                let i = c.selected;
                e.prevent_default();
                self.accept_completion(i);
                return true;
            }
            "Escape" => {
                e.prevent_default();
                self.close_completion();
                return true;
            }
            _ => return false,
        }
        e.prevent_default();
        self.notify();
        true
    }

    /// Scrolls the editor so `rect` is visible with some margin.
    fn scroll_into_view(&self, rect: web_sys::DomRect) {
        let Some(scroller) = self.root.parent_element() else { return };
        let view = scroller.get_bounding_client_rect();
        let margin = 48.0;
        if rect.bottom() > view.bottom() - margin {
            scroller.set_scroll_top(scroller.scroll_top() + (rect.bottom() - view.bottom() + margin) as i32);
        } else if rect.top() < view.top() + margin {
            scroller.set_scroll_top(scroller.scroll_top() - (view.top() + margin - rect.top()) as i32);
        }
    }

    fn after_edit(&mut self) {
        self.render();
        self.apply_selection();
        self.scroll_to_caret();
        self.update_completion();
        self.notify();
    }

    // ---- input ----

    fn on_before_input(&mut self, e: &InputEvent) {
        let kind = e.input_type();
        if matches!(kind.as_str(), "insertCompositionText" | "deleteCompositionText") {
            return; // Composition text is committed on compositionend.
        }
        e.prevent_default();
        if kind == "insertFromComposition" {
            if let Some(data) = e.data() {
                self.commit_composition(&data);
            }
            return;
        }
        if kind == "deleteByComposition" {
            return;
        }
        self.sync_selection();
        let (starts, root) = self.map();
        let target = target_range(e, &dom::Map { root, blocks: &self.elems, starts: &starts });
        let data = e.data().or_else(|| e.data_transfer().and_then(|d| d.get_data("text/plain").ok()));
        if self.cell_input(&kind, data.as_deref(), target.clone()) {
            return;
        }
        // What a table's cell can hold of it, if in one.
        let wrap = |ed: &mut Editor, mark: &str| {
            let st = ed.state();
            let e = ed.guarded(&st, edit::toggle_wrap(&st, mark, mark));
            ed.apply(e);
        };
        match kind.as_str() {
            "insertText" | "insertReplacementText" => {
                let Some(data) = data else { return };
                match target.filter(|_| kind == "insertReplacementText") {
                    Some(r) => {
                        self.apply(edit::replace(&self.state(), r, &data));
                    }
                    None => {
                        let paired = self.pair_brackets && self.apply_some(edit::type_bracket(&self.state(), &data));
                        if !paired {
                            self.apply(edit::insert(&self.state(), &data));
                        }
                    }
                }
            }
            "insertParagraph" | "insertLineBreak" => {
                self.newline(kind == "insertLineBreak");
            }
            "deleteContentBackward" | "deleteContentForward" if !self.state().selection().is_empty() => {
                let r = edit::widen_deletion(self.state().analysis().document(), self.state().selection().range());
                self.apply(edit::replace(&self.state(), r, ""));
            }
            "deleteContentBackward" => {
                let paired = self.pair_brackets && self.apply_some(edit::delete_pair(&self.state()));
                if !paired {
                    self.apply_some(edit::delete_backward(&self.state()));
                }
            }
            "deleteContentForward" => {
                self.apply_some(edit::delete_forward(&self.state()));
            }
            k if k.starts_with("delete") => match target {
                Some(r) if !r.is_empty() => {
                    let r = edit::widen_deletion(self.state().analysis().document(), r);
                    self.apply(edit::replace(&self.state(), r, ""));
                }
                _ if k.contains("Backward") => {
                    self.apply_some(edit::delete_backward(&self.state()));
                }
                _ => {
                    self.apply_some(edit::delete_forward(&self.state()));
                }
            },
            "insertFromDrop" => {
                if let Some(text) = data {
                    self.apply(edit::paste(&self.state(), &text));
                }
            }
            "historyUndo" => return self.undo(),
            "historyRedo" => return self.redo(),
            "formatBold" => wrap(self, "**"),
            "formatItalic" => wrap(self, "*"),
            "formatStrikeThrough" => wrap(self, "~~"),
            // From the system's Font menu (the right click's, too), as
            // Format's own items write them.
            "formatSubscript" => wrap(self, "~"),
            "formatSuperscript" => wrap(self, "^"),
            _ => return,
        }
        self.after_edit();
    }

    fn on_composition_start(&mut self) {
        // A click pressed before it is not completed by its release.
        self.clicks.cancel();
        self.sync_selection();
        self.composing = Some(self.state());
        // What is composed shows, in the cell selected too.
        let _ = self.root.class_list().remove_1("cells");
        self.drawn();
    }

    fn commit_composition(&mut self, data: &str) {
        let Some(st) = self.composing.take() else { return };
        let sel = st.selection();
        // The browser edited the DOM during composition: rebuild what it touched.
        self.invalidate(sel.range().start, sel.range().end);
        // One of cells with no text in the source can't hold it.
        let nowhere = sel.cells.is_some() && self.composed_in_cell(&st, data).is_none();
        if !nowhere && (!data.is_empty() || !sel.is_empty()) {
            let in_cell = self.composed_in_cell(&st, data);
            let paired = in_cell.is_some();
            let e = in_cell.unwrap_or_else(|| edit::replace(&st, sel.range(), data));
            if let Err(why) = self.commit(e.change, e.kind) {
                // The text changed while composing: what was composed was
                // typed over another text, and is dropped.
                web_sys::console::warn_1(&format!("composition not applied: {why:?}").into());
                self.invalidate(0, usize::MAX);
            } else if paired {
                self.apply_some(table_edit::text::pair(&self.state()));
            }
        }
        self.after_edit();
    }

    /// Forces the blocks covering `start..end` to be rebuilt on next render.
    fn invalidate(&mut self, start: usize, end: usize) {
        for b in &mut self.view {
            if b.span.start <= end && start <= b.span.end {
                b.html.clear();
            }
        }
    }

    /// The Mac's Ctrl+K and Ctrl+Y, which WebKit takes for a one-character
    /// delete and ignores; true when it was one.
    fn mac_key(&mut self, e: &KeyboardEvent) -> bool {
        let key = e.key();
        let control = e.ctrl_key() && !e.meta_key() && !e.alt_key() && !e.shift_key();
        if !control || !matches!(key.as_str(), "k" | "y") || !is_mac() {
            return false;
        }
        e.prevent_default();
        self.sync_selection();
        if key == "k" {
            self.killed = self.kill_in_cell().unwrap_or_else(|| {
                let (e, killed) = edit::kill_line(&self.state());
                self.apply(e);
                killed
            });
            self.after_edit();
        } else if !self.killed.is_empty() {
            let killed = self.killed.clone();
            if !self.paste_over_cell(&killed) {
                let st = self.state();
                let e = self.guarded(&st, edit::insert(&st, &killed));
                self.apply(e);
                self.after_edit();
            }
        }
        true
    }

    fn on_keydown(&mut self, e: &KeyboardEvent) {
        // A key between presses ends the click they would continue.
        self.clicks.cancel();
        if e.is_composing() {
            return;
        }
        if self.completion_key(e) {
            return;
        }
        let key = e.key();
        // Keys pressed in quick succession can arrive before the
        // `selectionchange` of the previous one: catch up first, so the
        // browser moves the caret through the syntax that move revealed.
        let navigation = key.starts_with("Arrow") || matches!(key.as_str(), "Home" | "End" | "PageUp" | "PageDown");
        if navigation && dom_selection() != *self.dom_selection.borrow() {
            self.on_selection_change();
        }
        self.key_moved = navigation;
        let held = e.shift_key() || e.meta_key() || e.ctrl_key() || e.alt_key();
        self.arrowed = key.starts_with("Arrow") && !held;
        if self.cell_key(e) {
            return;
        }
        let cmd = e.meta_key() || e.ctrl_key();
        // ⌘Enter acts on what the caret is in, as clicking it would: once
        // a press, not again as the key repeats.
        if key == "Enter" && cmd && !e.shift_key() && !e.alt_key() {
            e.prevent_default();
            if !e.repeat() {
                self.sync_selection();
                self.act();
            }
            return;
        }
        if key == "Tab" && !cmd && !e.alt_key() {
            e.prevent_default();
            self.sync_selection();
            if self.apply_some(edit::indent(&self.state(), e.shift_key())) {
                self.after_edit();
            }
            return;
        }
        // Enter here rather than by its input event: WebKit reports Shift+Enter
        // as a new paragraph, losing the line break it asks for.
        if key == "Enter" && !cmd {
            e.prevent_default();
            self.sync_selection();
            self.newline(e.shift_key());
            self.after_edit();
            return;
        }
        if self.mac_key(e) {
            return;
        }
        // Inside the app the native menu owns these shortcuts.
        if !cmd || tauri::available() {
            return;
        }
        let handled = match (key.to_lowercase().as_str(), e.shift_key()) {
            ("z", false) => {
                self.undo();
                true
            }
            ("z", true) | ("y", false) => {
                self.redo();
                true
            }
            ("b", false) => {
                self.format(Format::Bold);
                true
            }
            ("i", false) => {
                self.format(Format::Italic);
                true
            }
            ("e", false) => {
                self.format(Format::Code);
                true
            }
            ("k", false) => {
                self.format(Format::Link);
                true
            }
            (d, false) if d.len() == 1 && ('0'..='6').contains(&d.chars().next().unwrap()) => {
                self.heading(d.parse().unwrap());
                true
            }
            _ => false,
        };
        if handled {
            e.prevent_default();
        }
    }

    fn on_selection_change(&mut self) {
        if self.composing.is_some() || !self.has_focus() {
            return;
        }
        if !self.pointer_down && !self.key_moved && self.select_more() {
            return;
        }
        let was = self.state().selection();
        if !self.sync_selection() {
            return;
        }
        if self.key_moved && std::mem::take(&mut self.arrowed) {
            self.stop_at_file(was);
        }
        // While dragging, wait for the mouse to settle before re-rendering.
        if self.pointer_down {
            return;
        }
        let replaced = self.render();
        if replaced || self.selection_resolved {
            self.apply_selection();
        }
        if std::mem::take(&mut self.key_moved) {
            self.scroll_to_caret();
        }
        self.close_stale_completion();
        self.notify_selection();
    }

    /// Moving away from the reference being typed closes its completion, as
    /// does selecting its cell.
    fn close_stale_completion(&mut self) {
        let sel = self.state().selection();
        let typing = |c: &Completion| sel.is_empty() && sel.cells.is_none() && sel.head == c.caret;
        if self.completion.as_ref().is_some_and(|c| !typing(c)) {
            self.close_completion();
        }
    }

    /// A press: offered to what it is on, as a click starting, unless it
    /// continues a click that absorbs it. Claimed, the browser does nothing
    /// with it; else the editor's default applies, which is the browser's
    /// but for a shift-press on a drawn element.
    fn on_pointer_down(&mut self, e: &MouseEvent) {
        self.pointer_down = true;
        self.key_moved = false;
        self.dragging = None;
        self.holding_cells = false;
        // For the menu, as the Mac's Control-click is: cells it is on stay
        // selected.
        let secondary = e.button() == 2 || e.button() == 0 && e.ctrl_key() && is_mac();
        if secondary && self.composing.is_none() && self.menu_press(e) {
            self.clicks.cancel();
            return e.prevent_default();
        }
        // Other buttons aren't clicks, and text being composed stays where
        // it is.
        if e.button() != 0 || self.composing.is_some() {
            self.clicks.cancel();
            return;
        }
        let Some(target) = e.target().and_then(|t| t.dyn_into::<Node>().ok()) else { return };
        if self.cell_press(&target, e.shift_key() && self.has_focus()) {
            self.clicks.cancel();
            return e.prevent_default();
        }
        // Where it is, if on any text or drawn element, and in what drawn.
        let (at, drawn) = self.with_map(|map| (map.press_point(&target), map.drawn_at(&target)));
        let outermost = drawn.last().cloned();
        // Shift extends the editor's selection, so only while it has one:
        // with the focus.
        let shift = e.shift_key() && self.has_focus();
        let command = e.meta_key() || e.ctrl_key();
        let count = u32::try_from(e.detail()).unwrap_or(1);
        let st = self.state();
        let press = self.clicks.press(count, st.version(), || {
            let gesture = Gesture { at: at?, kind: GestureKind::Click { shift, command, count, drawn } };
            interact::dispatch(&interact::targets_at(&st, &gesture), &gesture, &st)
        });
        match press {
            Press::Absorbed | Press::Claimed => {
                // Released elsewhere, it is no drag of text.
                if let Some(pressed) = &mut self.pressed_cell {
                    pressed.claimed = true;
                }
                e.prevent_default();
            }
            Press::Unclaimed => {
                // The browser puts no caret in a drawn element: a
                // shift-press on one extends the selection over all of
                // what shows, the outermost (a table, with the formula in
                // it), so as not to split its source.
                if shift && let Some(drawn) = outermost {
                    e.prevent_default();
                    self.extend_over(drawn);
                }
            }
        }
    }

    /// Extends the selection over `range`, from its anchor.
    fn extend_over(&mut self, range: Range<usize>) {
        let anchor = self.state().selection().anchor;
        let sel = Selection::new(anchor, if anchor <= range.start { range.end } else { range.start });
        self.execute(Outcome { effect: Effect::Select(sel), focus: false, scroll: Scroll::ToCaret });
    }

    /// `f` of the map between this view's DOM and the source.
    fn with_map<R>(&self, f: impl FnOnce(&dom::Map) -> R) -> R {
        let (starts, root) = self.map();
        f(&dom::Map { root, blocks: &self.elems, starts: &starts })
    }

    fn on_pointer_move(&mut self, e: &MouseEvent) {
        if self.pointer_down
            && self.composing.is_none()
            && let Some(node) = e.target().and_then(|t| t.dyn_into::<Node>().ok())
        {
            self.cell_drag(&node);
        }
    }

    fn on_pointer_up(&mut self, e: &MouseEvent) {
        if self.composing.is_none() && self.cell_release(e.client_x().into(), e.client_y().into()) {
            self.pointer_down = false;
            self.clicks.cancel();
            return;
        }
        self.pointer_down = false;
        // Text being composed keeps the selection it started from, which
        // its commit is bound to.
        if self.composing.is_some() {
            return;
        }
        if self.sync_selection() && (self.render() || self.selection_resolved) {
            self.apply_selection();
        }
        // Selection changes while pressed left it open.
        self.close_stale_completion();
        self.notify_selection();
        // A release of the primary button completing a click performs what
        // claimed its press.
        if e.button() != 0 {
            return;
        }
        let at =
            e.target().and_then(|t| t.dyn_into::<Node>().ok()).and_then(|n| self.with_map(|map| map.press_point(&n)));
        if let Some(done) = self.clicks.release(at, self.state().version()) {
            if let Some(outcome) = done.action.perform(&self.state()) {
                self.execute(outcome);
            }
            self.clicks.performed(done.absorbs, done.count, self.state().version());
        }
    }

    /// Acts on the innermost element the caret is in that does something
    /// when acted on: checks a task, follows a link.
    fn act(&mut self) {
        let st = self.state();
        let gesture = Gesture { at: st.selection().head, kind: GestureKind::Act };
        let interaction = interact::dispatch(&interact::targets_at(&st, &gesture), &gesture, &st);
        if let Some(outcome) = interaction.and_then(|i| i.action.perform(&st)) {
            self.execute(outcome);
        }
    }

    /// Carries out what an interaction's action gave: its effect, then the
    /// focus and the scrolling it asks for.
    fn execute(&mut self, o: Outcome) {
        // What changed: the document (`Some(true)`), only the selection
        // (`Some(false)`), or neither (`None`).
        let edited = match o.effect {
            Effect::Edit(edit) => {
                if !self.apply(edit) {
                    return;
                }
                Some(true)
            }
            Effect::Select(sel) => {
                self.set_selection(sel);
                Some(false)
            }
            Effect::Source(caret) => {
                self.open_source(caret);
                Some(false)
            }
            Effect::OpenUrl(url) => {
                wasm_bindgen_futures::spawn_local(async move { tauri::open_url(&url).await });
                None
            }
        };
        if edited.is_some() {
            self.render();
            // Rendering may have replaced the nodes the DOM selection was in.
            self.apply_selection();
        }
        // After the selection is placed, so focusing keeps it.
        if o.focus && !self.has_focus() {
            dom::focus_without_scroll(&self.root);
        }
        match o.scroll {
            Scroll::Still => {}
            Scroll::ToCaret => self.scroll_to_caret(),
            Scroll::BlockToTop => self.scroll_block_to_top(self.state().selection().head),
        }
        match edited {
            Some(true) => {
                self.update_completion();
                self.notify();
            }
            Some(false) => {
                self.close_stale_completion();
                self.notify_selection();
            }
            None => {}
        }
    }

    /// Tells that what is drawn or selected may have changed.
    fn drawn(&self) {
        if let Some(f) = &self.on_drawn {
            f();
        }
    }

    /// The selected source text.
    pub fn selected_text(&mut self) -> String {
        self.sync_selection();
        self.state().text()[self.state().selection().range()].to_owned()
    }

    fn on_copy(&mut self, e: &ClipboardEvent, cut: bool) {
        self.sync_selection();
        if let Some((text, html)) = self.copied_cells() {
            e.prevent_default();
            if let Some(dt) = e.clipboard_data() {
                let _ = dt.set_data("text/plain", &text);
                html.map(|html| dt.set_data("text/html", &html));
            }
            if cut {
                self.cell_input("deleteByCut", None, None);
            }
            return;
        }
        if self.cells().is_some() {
            e.prevent_default();
            return self.say(cells::NOT_YET_DRAWN);
        }
        if self.state().selection().is_empty() {
            return;
        }
        // All of a bold word's text is the bold word: its hidden markers
        // come along, so it pastes bold and leaves no empty `****`.
        let r = edit::widen_deletion(self.state().analysis().document(), self.state().selection().range());
        let text = self.state().text()[r.clone()].to_owned();
        e.prevent_default();
        if let Some(dt) = e.clipboard_data() {
            let _ = dt.set_data("text/plain", &text);
        }
        if cut {
            self.apply(edit::replace(&self.state(), r, ""));
            self.after_edit();
        }
    }

    /// Text dropped at a point of the window: moved there from this editor
    /// (copied with `copy`), or put there from elsewhere. In the app the
    /// window takes the drop, and the page learns of it afterwards.
    pub fn drop_text_at(&mut self, x: f64, y: f64, text: &str, copy: bool) {
        let dragging = self.dragging.take();
        let Some(to) = self.source_at_point(x, y) else { return };
        let st = self.state();
        let from = match dragging {
            Some((start, end)) => {
                // Dragged from an older text: it is not there to move.
                let (Some(start), Some(end)) = (st.resolve(start), st.resolve(end)) else { return };
                Some(start..end)
            }
            None if !text.is_empty() => None,
            None => return,
        };
        if self.apply_some(self.dropped(&st, from, to, text, copy)) {
            self.after_edit();
        }
    }

    /// The source position under a point of the window.
    fn source_at_point(&self, x: f64, y: f64) -> Option<usize> {
        let (node, offset) = dom::point_at(x, y)?;
        let (starts, root) = self.map();
        dom::Map { root, blocks: &self.elems, starts: &starts }.to_source(&node, offset)
    }

    fn on_paste(&mut self, e: &ClipboardEvent) {
        e.prevent_default();
        // Text being composed is the input method's until it is committed:
        // the page shows it, the source doesn't have it yet.
        if self.composing.is_some() {
            return;
        }
        let Some(data) = e.clipboard_data() else { return };
        let text = data.get_data("text/plain").unwrap_or_default();
        // Text wins: apps like Word put a picture of copied text on the
        // clipboard too.
        if text.is_empty()
            && let (Some(f), Some(files)) = (self.on_image_paste.clone(), data.files())
        {
            let images: Vec<web_sys::File> =
                (0..files.length()).filter_map(|i| files.get(i)).filter(|f| f.type_().starts_with("image/")).collect();
            if !images.is_empty() {
                self.sync_selection();
                return f(images);
            }
        }
        if text.is_empty() {
            return;
        }
        self.sync_selection();
        if self.paste_over_cell(&text) {
            return;
        }
        let st = self.state();
        let e = self.pasted(&st, &text);
        self.apply(e);
        self.after_edit();
    }
}

/// Looks up rendered resources, noting which are missing.
/// The font family the front matter names, which formulas set their text
/// in; `None` for the bundled STIX Two Text.
/// The paper the front matter sets, which charts are drawn on.
fn paper(snapshot: &Snapshot) -> rinee_core::pdf::Paper {
    match snapshot.analysis().semantics().settings().paper {
        rinee_core::rinc::front_matter::Paper::A4 => rinee_core::pdf::Paper::A4,
        rinee_core::rinc::front_matter::Paper::Letter => rinee_core::pdf::Paper::Letter,
    }
}

fn math_font(snapshot: &Snapshot) -> Option<String> {
    rinee_core::pdf::text_font(snapshot.analysis().document()).map(str::to_owned)
}

/// The body text's size in points, which figures sized in `em` measure.
fn em(snapshot: &Snapshot) -> f32 {
    rinee_core::pdf::em(snapshot.analysis().semantics().settings())
}

/// A new session's id: each document opened is a new session, so a
/// revision counted again from 0 is never taken for an older one.
fn next_session() -> SessionId {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    SessionId(NEXT.fetch_add(1, Ordering::Relaxed))
}

struct Lookup<'a> {
    /// The document's errors, in source order.
    errors: &'a [rinee_core::Diagnostic],
    math: &'a HashMap<MathKey, Res>,
    /// The font the front matter names for formulas' text.
    math_font: Option<String>,
    /// The resource context.
    context: u64,
    images: &'a HashMap<ImageKey, Res<html::Image>>,
    numbering: &'a refs::Numbering,
    bibliography: &'a rinee_core::cite::Bibliography,
    semantics: &'a rinee_core::rinc::semantics::Semantics,
    /// The semantics' anchors by name, made at the first `#` link.
    anchors: std::cell::OnceCell<rinee_core::rinc::semantics::AnchorIndex<'a>>,
    /// Formulas to typeset, each with what the backend is sent of it.
    missing_math: RefCell<Vec<(MathKey, Standalone)>>,
    missing_images: RefCell<Vec<ImageKey>>,
    drawings: &'a Drawings,
    chart_page: ChartPage,
    /// Charts, plots and files' tables to draw.
    missing_charts: RefCell<Vec<Need>>,
    /// Where the table that shows its source starts.
    open: Option<usize>,
}

/// What a chart is drawn on, besides its source: the resource context its
/// file is found in, and the page the front matter sets.
struct ChartPage {
    context: ResourceContext,
    font: Option<String>,
    paper: rinee_core::pdf::Paper,
    em: f32,
}

impl ChartPage {
    fn of(snapshot: &Snapshot, context: ResourceContext) -> Self {
        Self { context, font: math_font(snapshot), paper: paper(snapshot), em: em(snapshot) }
    }

    /// What draws the block `source` holds, a chart or table from the data
    /// file `path`.
    fn of_source(&self, source: &str, path: Option<&str>) -> Need {
        let ChartPage { context, font, paper, em } = self;
        let request = ChartRequest {
            context: context.clone(),
            font: font.clone(),
            paper: *paper,
            em: *em,
            source: source.to_owned(),
        };
        Need::new(request.encode(), path)
    }

    /// What draws the block `b` of `text`, if it is a chart, a plot or a
    /// table with a file.
    fn need(&self, text: &str, b: &rinee_core::rinc::ast::Block) -> Option<Need> {
        let path = match &b.kind {
            BlockKind::Chart(c) => Some(c.path.as_str()),
            BlockKind::Table(t) => Some(t.file()?.path.as_str()),
            BlockKind::Plot(_) => None,
            _ => return None,
        };
        Some(self.of_source(&text[b.span.clone()], path))
    }
}

impl Resources for Lookup<'_> {
    fn open(&self, start: usize) -> bool {
        self.open == Some(start)
    }

    fn citation(&self, start: usize) -> Option<String> {
        self.bibliography.citations.get(&start).cloned()
    }

    fn entries(&self) -> &[rinee_core::cite::Entry] {
        &self.bibliography.entries
    }

    fn number(&self, start: usize) -> Option<String> {
        self.numbering.blocks.get(&start).cloned()
    }

    fn em(&self) -> f32 {
        rinee_core::pdf::em(self.semantics.settings())
    }

    fn has_anchor(&self, anchor: &str) -> bool {
        self.anchors.get_or_init(|| self.semantics.anchor_index()).get(anchor).is_some()
    }

    fn reference(&self, label: &str) -> RefTarget {
        match self.numbering.targets.get(label) {
            Some(t) => RefTarget::Text(t.text.clone()),
            None => RefTarget::Missing,
        }
    }

    fn footnote(&self, id: &str) -> html::NoteTarget {
        match self.numbering.footnotes.get(id) {
            Some((0, _)) => html::NoteTarget::Unknown,
            Some((n, text)) => html::NoteTarget::Note(*n, text.clone()),
            None => html::NoteTarget::Missing,
        }
    }

    /// A formula typeset as the PDF sets it, once the backend has.
    fn math_svg(&self, math: &str, parsed: &rinee_core::rinc::math::Parsed, display: bool) -> Option<String> {
        let key = (math.to_owned(), display, self.math_font.clone(), self.context);
        match self.math.get(&key) {
            Some(Res::Ready(svg)) => Some(svg.clone()),
            Some(_) => None,
            None => {
                let mode = if display { Mode::Display } else { Mode::Inline };
                let formula = Standalone { source: math.into(), mode, parsed: parsed.clone() };
                self.missing_math.borrow_mut().push((key, formula));
                None
            }
        }
    }

    /// The first error within `span`, as the status bar says it.
    fn error_at(&self, span: &std::ops::Range<usize>) -> Option<String> {
        let first = self.errors.partition_point(|d| d.span.start < span.start);
        let mut within = self.errors[first..].iter().take_while(|d| d.span.start <= span.end);
        within.find(|d| d.span.end <= span.end).map(ToString::to_string)
    }

    /// A chart drawn as the PDF draws it, once the backend has: from the
    /// version of its file that everything from it shows.
    fn chart(&self, source: &str, path: Option<&str>) -> Option<String> {
        let need = self.chart_page.of_source(source, path);
        let shown = self.drawings.shown(&need).and_then(|d| d.html.clone());
        self.missing_charts.borrow_mut().push(need);
        shown
    }

    /// The document's own images, from the backend, and `data:` URLs as
    /// they are. Images from the web aren't fetched, nor files outside the
    /// document's folder: the check reports them.
    fn image(&self, path: &str) -> Option<html::Image> {
        if path.starts_with("data:") {
            return Some(html::Image { src: path.to_owned(), size: None });
        }
        rinee_core::rin::own_image_path(path)?;
        let key = (self.context, path.to_owned());
        match self.images.get(&key) {
            Some(Res::Ready(image)) => Some(image.clone()),
            Some(_) => None,
            None => {
                self.missing_images.borrow_mut().push(key);
                None
            }
        }
    }
}

/// HTML with the active markers removed: equal results mean two renderings
/// differ only in which nodes are active. (` on"` cannot occur in escaped text.)
fn strip_active(html: &str) -> String {
    html.replace(" on\"", "\"")
}

fn create_blocks(html: &str) -> Vec<Element> {
    let doc = web_sys::window().unwrap().document().unwrap();
    let template: HtmlTemplateElement = doc.create_element("template").unwrap().unchecked_into();
    template.set_inner_html(html);
    let children = template.content().children();
    (0..children.length()).filter_map(|i| children.item(i)).collect()
}

/// Copies class attributes from a rendering with identical structure.
fn patch_classes(el: &Element, html: &str) {
    let Some(new) = create_blocks(html).into_iter().next() else { return };
    fn walk(old: &Element, new: &Element) {
        let (oc, nc) = (old.get_attribute("class"), new.get_attribute("class"));
        if oc != nc {
            match nc {
                Some(c) => {
                    let _ = old.set_attribute("class", &c);
                }
                None => {
                    let _ = old.remove_attribute("class");
                }
            }
        }
        let (ok, nk) = (old.children(), new.children());
        for i in 0..ok.length().min(nk.length()) {
            if let (Some(a), Some(b)) = (ok.item(i), nk.item(i)) {
                walk(&a, &b);
            }
        }
    }
    walk(el, &new);
}

/// Draws `new` in `el`, which shows `old`, by replacing the table cells that
/// changed, if that is all there is to it.
fn patch_cells(el: &Element, old: &str, new: &str) -> bool {
    let Some(patch) = cell_patch::between(old, new) else { return false };
    let Ok(shown) = el.query_selector_all("[data-cell]") else { return false };
    let html: String = patch.cells.iter().map(|(_, html)| *html).collect();
    let cells: Vec<Element> = patch.cells.iter().filter_map(|(i, _)| shown.get(*i)?.dyn_into().ok()).collect();
    let made = create_blocks(&html);
    if cells.len() != patch.cells.len() || made.len() != cells.len() {
        return false;
    }
    for (cell, made) in cells.iter().zip(&made) {
        let _ = cell.replace_with_with_node_1(made);
    }
    let Ok(placed) = el.query_selector_all("[data-o], [data-ws], [data-ts]") else { return false };
    if placed.length() != patch.placed {
        return false;
    }
    for (i, name, value) in patch.places {
        if let Some(el) = placed.get(i).and_then(|n| n.dyn_into::<Element>().ok()) {
            let _ = el.set_attribute(name, value);
        }
    }
    true
}

fn index_in_parent(parent: &Node, child: &Node) -> u32 {
    let nodes = parent.child_nodes();
    (0..nodes.length()).find(|&i| nodes.get(i).is_some_and(|n| n == *child)).unwrap_or(0)
}

/// The source range an input event targets, if the browser says.
pub fn is_mac() -> bool {
    let w = web_sys::window().unwrap();
    js_sys::Reflect::get(&w, &"navigator".into())
        .and_then(|n| js_sys::Reflect::get(&n, &"platform".into()))
        .ok()
        .and_then(|p| p.as_string())
        .is_some_and(|p| p.starts_with("Mac"))
}

fn target_range(e: &InputEvent, map: &dom::Map) -> Option<std::ops::Range<usize>> {
    let ranges = e.get_target_ranges();
    let r: StaticRange = ranges.get(0).dyn_into().ok()?;
    let a = map.to_source(&r.start_container(), r.start_offset())?;
    let b = map.to_source(&r.end_container(), r.end_offset())?;
    Some(a.min(b)..a.max(b))
}

fn listen<E: JsCast + 'static>(target: &EventTarget, name: &str, mut f: impl FnMut(E) + 'static) {
    let closure = Closure::<dyn FnMut(Event)>::new(move |e: Event| f(e.unchecked_into::<E>()));
    let _ = target.add_event_listener_with_callback(name, closure.as_ref().unchecked_ref());
    closure.forget();
}

/// Runs `f` on the editor unless it is already busy (re-entrant events).
fn with(ed: &Weak<RefCell<Editor>>, f: impl FnOnce(&mut Editor)) {
    if let Some(ed) = ed.upgrade()
        && let Ok(mut ed) = ed.try_borrow_mut()
    {
        f(&mut ed);
    }
}

fn install_listeners(ed: &Handle) {
    let root: EventTarget = ed.borrow().root.clone().into();
    let doc: EventTarget = web_sys::window().unwrap().document().unwrap().into();
    let w = Rc::downgrade(ed);

    let me = w.clone();
    listen(&root, "beforeinput", move |e: InputEvent| with(&me, |ed| ed.on_before_input(&e)));
    let me = w.clone();
    listen(&root, "compositionstart", move |_: CompositionEvent| with(&me, |ed| ed.on_composition_start()));
    let me = w.clone();
    listen(&root, "compositionend", move |e: CompositionEvent| {
        let data = e.data().unwrap_or_default();
        with(&me, |ed| ed.commit_composition(&data));
    });
    let me = w.clone();
    listen(&root, "keydown", move |e: KeyboardEvent| with(&me, |ed| ed.on_keydown(&e)));
    let me = w.clone();
    listen(&root, "mousedown", move |e: MouseEvent| with(&me, |ed| ed.on_pointer_down(&e)));
    let me = w.clone();
    listen(&doc, "mouseup", move |e: MouseEvent| with(&me, |ed| ed.on_pointer_up(&e)));
    let me = w.clone();
    listen(&doc, "mousemove", move |e: MouseEvent| {
        // Moves come many a second, most with no button held.
        if e.buttons() != 0 {
            with(&me, |ed| ed.on_pointer_move(&e));
        }
    });
    let me = w.clone();
    listen(&doc, "selectionchange", move |_: Event| with(&me, |ed| ed.on_selection_change()));
    // Focus lost, to the page or the window, ends the click in progress.
    let me = w.clone();
    listen(&root, "blur", move |_: Event| with(&me, |ed| ed.clicks.cancel()));
    let me = w.clone();
    let window: EventTarget = web_sys::window().unwrap().into();
    listen(&window, "blur", move |_: Event| with(&me, |ed| ed.clicks.cancel()));
    // An empty cell selected has no text for WebKit to copy or cut, which
    // then doesn't ask, but for this.
    for name in ["beforecopy", "beforecut"] {
        let me = w.clone();
        listen(&root, name, move |e: Event| {
            with(&me, |ed| {
                if ed.cells().is_some() {
                    e.prevent_default();
                }
            })
        });
    }
    let me = w.clone();
    listen(&root, "copy", move |e: ClipboardEvent| with(&me, |ed| ed.on_copy(&e, false)));
    let me = w.clone();
    listen(&root, "cut", move |e: ClipboardEvent| with(&me, |ed| ed.on_copy(&e, true)));
    let me = w.clone();
    listen(&root, "paste", move |e: ClipboardEvent| with(&me, |ed| ed.on_paste(&e)));
    listen(&root, "dragover", move |e: Event| e.prevent_default());
    let me = w.clone();
    listen(&root, "dragstart", move |_: web_sys::DragEvent| {
        with(&me, |ed| {
            ed.sync_selection();
            let st = ed.state();
            let r = st.selection().range();
            ed.dragging = (!r.is_empty()).then(|| (st.anchor(r.start), st.anchor(r.end)));
        })
    });
    let me = w;
    listen(&root, "drop", move |e: web_sys::DragEvent| {
        e.prevent_default();
        let text = e.data_transfer().and_then(|d| d.get_data("text/plain").ok()).unwrap_or_default();
        with(&me, |ed| ed.drop_text_at(e.client_x().into(), e.client_y().into(), &text, e.alt_key()));
    });
}

/// A DOM selection: anchor node and offset, focus node and offset.
type DomSelection = (Node, u32, Node, u32);

fn dom_selection() -> Option<DomSelection> {
    let s = web_sys::window()?.get_selection().ok()??;
    Some((s.anchor_node()?, s.anchor_offset(), s.focus_node()?, s.focus_offset()))
}

/// Where the caret is on screen: the selection's moving end, not all of
/// it, or, where that measures nothing (a blank line), what holds it.
/// Blocks the editor just created measure at their placeholder height
/// until the next frame, so read this then.
pub fn caret_rect() -> Option<web_sys::DomRect> {
    let window = web_sys::window()?;
    let s = window.get_selection().ok()??;
    let node = s.focus_node()?;
    let caret = window.document()?.create_range().ok()?;
    caret.set_start(&node, s.focus_offset()).ok()?;
    caret.collapse_with_to_start(true);
    let mut rect = caret.get_bounding_client_rect();
    if rect.height() == 0.0
        && let Some(el) = node.dyn_ref::<Element>().cloned().or_else(|| node.parent_element())
    {
        rect = el.get_bounding_client_rect();
    }
    Some(rect)
}
