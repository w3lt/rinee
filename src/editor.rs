//! The editing surface: a contenteditable element whose content is always
//! rendered from the source buffer. Every input is intercepted and applied
//! to the buffer, then the view is re-rendered and the caret restored.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use rinee_core::ast::Document;
use rinee_core::find::{self, FindOptions};
use rinee_core::html::{self, RefTarget, Resources, ViewBlock};
use rinee_core::{Buffer, Color, EditKind, Selection, edit};
use rinee_core::{outline, refs};
use serde::Serialize;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use web_sys::{
    ClipboardEvent, CompositionEvent, Element, Event, EventTarget, HtmlElement, HtmlTemplateElement, InputEvent,
    KeyboardEvent, MouseEvent, Node, StaticRange,
};

use crate::{dom, tauri};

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
    pub outline: Vec<outline::Entry>,
    /// The outline entry of the section the caret is in.
    pub section: Option<usize>,
    /// Labels offered for the reference being typed.
    pub completion: Option<CompletionStatus>,
}

/// Labels offered while typing a reference, and where to show them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CompletionStatus {
    /// (label, what a reference to it reads as)
    pub items: Vec<(String, String)>,
    pub selected: usize,
}

/// An open reference completion.
struct Completion {
    /// The typed label, which accepting replaces.
    range: std::ops::Range<usize>,
    items: Vec<(String, String)>,
    selected: usize,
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
    rev: u64,
    matches: Vec<std::ops::Range<usize>>,
    current: Option<usize>,
}

/// Painting this many highlights is plenty; beyond it they only slow typing.
const MAX_PAINTED_MATCHES: usize = 1000;

#[derive(Clone, Debug, PartialEq)]
enum Res {
    Pending,
    Ready(String),
    /// Why it failed.
    Failed(String),
}

/// Changes to a table's columns and rows.
#[derive(Clone, Copy, Debug)]
pub enum TableOp {
    ColumnBefore,
    ColumnAfter,
    DeleteColumn,
    RowAbove,
    RowBelow,
    DeleteRow,
    Align(rinee_core::ast::Align),
}

/// Formatting commands from the menu or shortcuts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Bold,
    Italic,
    Underline,
    Strike,
    Highlight,
    Subscript,
    Superscript,
    Code,
    Math,
    Link,
}

/// A rendered piece is reusable while its kind, text, relation to the
/// selection and block numbers stay the same.
type PieceKey = (u8, String, Option<(usize, usize)>, Vec<String>);

pub struct Editor {
    root: HtmlElement,
    buf: Buffer,
    doc: Document,
    parsed_rev: Option<u64>,
    view: Vec<ViewBlock>,
    elems: Vec<Element>,
    math: HashMap<(String, bool), Res>,
    /// Mermaid diagrams, by their code.
    diagrams: HashMap<String, Res>,
    images: HashMap<String, Res>,
    /// Rendered pieces by (kind, source text, selection key).
    piece_cache: HashMap<PieceKey, String>,
    /// Block numbers and what references point to, for showing them.
    numbering: refs::Numbering,
    /// The names `#anchor` links can use.
    anchors: std::collections::HashSet<String>,
    /// The link definitions, `[label]: url`, which reference links anywhere follow.
    link_defs: Vec<(String, String)>,
    /// The section last reported to the status listener.
    section: std::cell::Cell<Option<usize>>,
    /// The selected word count last reported to the status listener.
    selected_words: std::cell::Cell<usize>,
    completion: Option<Completion>,
    /// The documents (or, for an image, the pictures) under this one's
    /// folder, for an address being typed: the folder, whether pictures,
    /// and the files once listed. Dropped when no address is.
    nearby: Option<(String, bool, Option<Vec<String>>)>,
    doc_path: Option<String>,
    saved_text: String,
    /// The selection when an IME composition started.
    composing: Option<Selection>,
    pointer_down: bool,
    /// The last selection sync moved a position across hidden syntax, so
    /// the DOM caret must be put back where the buffer says.
    selection_resolved: bool,
    /// A navigation key was pressed: the selection change it brings
    /// scrolls to the caret, since re-rendering for it can lose WebKit's
    /// own scroll (⌘↑ to a heading left the view at the bottom).
    key_moved: bool,
    /// The DOM selection as last read or set; a different one means a
    /// `selectionchange` is still on its way.
    dom_selection: std::cell::RefCell<Option<DomSelection>>,
    /// HTML (empty for none) and plain text for the copy that `copy_rich`
    /// triggers.
    rich_copy: Option<(String, String)>,
    /// Citations as formatted for the bibliography, for rich copies.
    citations: rinee_core::export::Citations,
    /// Whether typed brackets get their closer.
    pair_brackets: bool,
    /// What Ctrl+K last deleted, for Ctrl+Y.
    killed: String,
    /// The text last dragged from this editor, until the next press: in the
    /// app the window takes the drop, and reports it after the drag ends.
    dragging: Option<std::ops::Range<usize>>,
    /// Whether the caret's line is kept at the middle of the window.
    typewriter: bool,
    /// Every block shows its Markdown, as if the caret were in it.
    source_mode: bool,
    on_status: Option<Rc<dyn Fn(Status)>>,
    search: Option<Search>,
    /// Receives image files pasted into the document.
    on_image_paste: Option<Rc<dyn Fn(Vec<web_sys::File>)>>,
    me: Weak<RefCell<Editor>>,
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
                buf: Buffer::new(""),
                doc: Document::default(),
                parsed_rev: None,
                view: Vec::new(),
                elems: Vec::new(),
                math: HashMap::new(),
                diagrams: HashMap::new(),
                images: HashMap::new(),
                piece_cache: HashMap::new(),
                numbering: refs::Numbering::default(),
                anchors: Default::default(),
                link_defs: Vec::new(),
                section: Default::default(),
                selected_words: Default::default(),
                completion: None,
                nearby: None,
                doc_path: None,
                saved_text: String::new(),
                composing: None,
                pointer_down: false,
                selection_resolved: false,
                key_moved: false,
                dom_selection: Default::default(),
                rich_copy: None,
                citations: Default::default(),
                pair_brackets: true,
                killed: String::new(),
                dragging: None,
                typewriter: false,
                source_mode: false,
                on_status: None,
                search: None,
                on_image_paste: None,
                me: me.clone(),
            })
        });
        install_listeners(&ed);
        ed.borrow_mut().render();
        ed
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
        let link = |p: &String| {
            if p.contains([' ', '(', ')', '<', '>']) { format!("![](<{p}>)") } else { format!("![]({p})") }
        };
        let text = paths.iter().map(link).collect::<Vec<_>>().join("\n\n");
        self.parse();
        edit::insert_block(&mut self.buf, &self.doc, &text);
        self.after_edit();
    }

    /// Moves the caret to `pos` and scrolls its block to the top.
    pub fn go_to(&mut self, pos: usize) {
        self.buf.set_selection(Selection::caret(pos));
        self.render();
        self.focus();
        let i = self.view.partition_point(|b| b.span.start <= pos).saturating_sub(1);
        if let (Some(el), Some(scroller)) = (self.elems.get(i), self.root.parent_element()) {
            let top = el.get_bounding_client_rect().top() - scroller.get_bounding_client_rect().top();
            scroller.set_scroll_top(scroller.scroll_top() + top as i32 - 24);
        }
        self.notify();
    }

    /// Puts the caret at a viewport point (where something was dropped).
    pub fn caret_to_point(&mut self, x: f64, y: f64) {
        if let Some(pos) = self.source_at_point(x, y) {
            self.buf.set_selection(Selection::caret(pos));
        }
    }

    pub fn set_status_listener(&mut self, f: Rc<dyn Fn(Status)>) {
        self.on_status = Some(f);
        self.notify();
    }

    /// Replaces the document (new file or opened file).
    pub fn load(&mut self, text: &str, path: Option<String>) {
        self.buf = Buffer::new(text);
        // A new buffer restarts its revision count: the parse is stale.
        self.parsed_rev = None;
        self.saved_text = text.to_owned();
        if self.doc_path != path {
            self.images.clear();
            self.piece_cache.clear();
        }
        self.doc_path = path;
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
        let len = self.buf.text().len();
        self.buf.replace(0..len, text, EditKind::Other);
        self.buf.break_undo_group();
        self.after_edit();
    }

    pub fn text(&self) -> &str {
        self.buf.text()
    }

    pub fn path(&self) -> Option<&str> {
        self.doc_path.as_deref()
    }

    pub fn is_dirty(&self) -> bool {
        self.buf.text() != self.saved_text
    }

    /// Records that `text` (a snapshot of the buffer) was saved to `path`.
    pub fn mark_saved(&mut self, text: String, path: String) {
        if self.doc_path.as_deref() != Some(&path) {
            self.images.clear();
            self.piece_cache.clear();
        }
        self.saved_text = text;
        self.doc_path = Some(path);
        self.render();
        self.notify();
    }

    /// The document's file now has `path`: unsaved changes stay unsaved.
    pub fn renamed(&mut self, path: String) {
        self.doc_path = Some(path);
        self.notify();
    }

    pub fn selection_range(&self) -> (usize, usize) {
        let s = self.buf.selection();
        (s.anchor, s.head)
    }

    /// Selects a source range and shows it.
    pub fn select(&mut self, anchor: usize, head: usize) {
        self.buf.set_selection(Selection::new(anchor, head));
        self.render();
        self.apply_selection();
    }

    pub fn focus(&self) {
        let _ = self.root.focus();
        self.apply_selection();
    }

    pub fn undo(&mut self) {
        if self.buf.undo() {
            self.after_edit();
        }
    }

    pub fn redo(&mut self) {
        if self.buf.redo() {
            self.after_edit();
        }
    }

    pub fn format(&mut self, f: Format) {
        self.sync_selection();
        match f {
            Format::Bold => edit::toggle_wrap(&mut self.buf, "**", "**"),
            Format::Italic => edit::toggle_wrap(&mut self.buf, "*", "*"),
            Format::Underline => edit::toggle_wrap(&mut self.buf, "<u>", "</u>"),
            Format::Strike => edit::toggle_wrap(&mut self.buf, "~~", "~~"),
            Format::Highlight => edit::toggle_wrap(&mut self.buf, "==", "=="),
            Format::Subscript => edit::toggle_wrap(&mut self.buf, "~", "~"),
            Format::Superscript => edit::toggle_wrap(&mut self.buf, "^", "^"),
            Format::Code => edit::toggle_wrap(&mut self.buf, "`", "`"),
            Format::Math => edit::toggle_wrap(&mut self.buf, "$", "$"),
            Format::Link => edit::link(&mut self.buf),
        }
        self.after_edit();
    }

    pub fn color(&mut self, color: Color, background: bool) {
        self.sync_selection();
        edit::color(&mut self.buf, color, background);
        self.after_edit();
    }

    pub fn heading(&mut self, level: u8) {
        self.sync_selection();
        edit::set_heading(&mut self.buf, level);
        self.after_edit();
    }

    /// Increase (`up`) or Decrease Heading Level.
    pub fn shift_heading(&mut self, up: bool) {
        self.sync_selection();
        edit::shift_heading(&mut self.buf, up);
        self.after_edit();
    }

    /// Takes the styling off the selection, or the text at the caret.
    pub fn clear_formatting(&mut self) {
        self.sync_selection();
        self.parse();
        edit::clear_formatting(&mut self.buf, &self.doc);
        self.after_edit();
    }

    /// Selects the caret's line, or adds the next one to whole lines.
    pub fn select_line(&mut self) {
        self.sync_selection();
        let r = edit::line_range(self.buf.text(), self.buf.selection());
        self.select(r.start, r.end);
    }

    /// Selects the word at the caret.
    pub fn select_word(&mut self) {
        self.sync_selection();
        if let Some(r) = edit::word_range(self.buf.text(), self.buf.selection().head) {
            self.select(r.start, r.end);
        }
    }

    /// Toggles `marker` on the lines the selection touches.
    pub fn line_marker(&mut self, marker: edit::LineMarker) {
        self.sync_selection();
        edit::toggle_line_marker(&mut self.buf, marker);
        self.after_edit();
    }

    /// Inserts the block template `name` (see `rinee_core::templates`)
    /// after the caret's block, with the caret inside it.
    pub fn insert_template(&mut self, name: &str) {
        let Some((text, sel)) = rinee_core::templates::template(name) else { return };
        self.sync_selection();
        self.parse();
        edit::insert_block_selecting(&mut self.buf, &self.doc, &text, sel);
        self.after_edit();
        self.focus();
    }

    /// Keeps the line being typed at the middle of the window, or stops.
    pub fn set_typewriter(&mut self, on: bool) {
        self.typewriter = on;
        let _ = self.root.class_list().toggle_with_force("typewriter", on);
    }

    /// Shows the Markdown of every block, formulas and tables as their
    /// source, or only around the caret again.
    pub fn set_source_mode(&mut self, on: bool) {
        if self.source_mode != on {
            self.source_mode = on;
            self.refresh();
        }
    }

    /// Fades every block but the one being written, or stops doing so.
    pub fn set_focus_mode(&self, on: bool) {
        let _ = self.root.class_list().toggle_with_force("focus", on);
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
        self.parse();
        edit::document_info(&mut self.buf, &self.doc, date);
        self.after_edit();
        self.focus();
    }

    /// Moves the lines holding the selection up or down one line.
    /// Pastes `text` as it is, whatever formatting it was copied with.
    pub fn paste_text(&mut self, text: &str) {
        self.sync_selection();
        if !text.is_empty() {
            edit::paste(&mut self.buf, text);
            self.after_edit();
        }
        self.focus();
    }

    pub fn move_lines(&mut self, up: bool) {
        self.sync_selection();
        if edit::move_lines(&mut self.buf, up) {
            self.after_edit();
        }
        self.focus();
    }

    /// Moves the caret's section past the one before (`up`) or after it.
    pub fn move_section(&mut self, up: bool) -> bool {
        self.sync_selection();
        self.parse();
        let moved = edit::move_section(&mut self.buf, &self.doc, up);
        if moved {
            self.after_edit();
        }
        self.focus();
        moved
    }

    /// Moves the section headed at `from` to before the heading at `to`, or
    /// to the end (`None`).
    pub fn move_section_to(&mut self, from: usize, to: Option<usize>) {
        self.parse();
        let to = to.unwrap_or(self.buf.text().len());
        if edit::move_section_to(&mut self.buf, &self.doc, from, to) {
            self.after_edit();
            self.focus();
        }
    }

    /// Adds a footnote at the caret and moves to its definition.
    pub fn insert_footnote(&mut self) {
        self.sync_selection();
        edit::insert_footnote(&mut self.buf);
        self.after_edit();
        self.focus();
    }

    /// Lines up the columns of the table holding the caret; false when
    /// there is none to format.
    /// Changes the columns or rows of the table holding the caret; false
    /// when there is no table, or nothing it can take away.
    pub fn table_edit(&mut self, op: TableOp) -> bool {
        self.sync_selection();
        self.parse();
        let done = match op {
            TableOp::ColumnBefore => edit::insert_column(&mut self.buf, &self.doc, true),
            TableOp::ColumnAfter => edit::insert_column(&mut self.buf, &self.doc, false),
            TableOp::DeleteColumn => edit::delete_column(&mut self.buf, &self.doc),
            TableOp::RowAbove => edit::insert_row(&mut self.buf, &self.doc, true),
            TableOp::RowBelow => edit::insert_row(&mut self.buf, &self.doc, false),
            TableOp::DeleteRow => edit::delete_row(&mut self.buf, &self.doc),
            TableOp::Align(a) => edit::align_column(&mut self.buf, &self.doc, a),
        };
        if done {
            self.after_edit();
        }
        self.focus();
        done
    }

    /// Rewrites LaTeX formulas as Typst math (see `edit::convert_latex_math`).
    pub fn convert_latex_math(&mut self) -> (usize, Vec<String>) {
        self.sync_selection();
        self.parse();
        let done = edit::convert_latex_math(&mut self.buf, &self.doc);
        if done.0 > 0 {
            self.after_edit();
        }
        self.focus();
        done
    }

    pub fn format_table(&mut self) -> bool {
        self.sync_selection();
        self.parse();
        let rev = self.buf.revision();
        if !edit::format_table(&mut self.buf, &self.doc) {
            return false;
        }
        if self.buf.revision() != rev {
            self.after_edit();
        }
        true
    }

    // ---- find and replace ----

    /// Starts or updates a search and selects the match nearest the caret.
    pub fn find(&mut self, query: &str, opts: FindOptions) {
        let from = self.buf.selection().range().start;
        let matches = find::find_all(self.buf.text(), query, opts);
        let current = find::nearest(&matches, from, false);
        self.search = Some(Search { query: query.to_owned(), opts, rev: self.buf.revision(), matches, current });
        self.show_match();
    }

    /// Selects the next (or previous) match, wrapping around.
    pub fn find_step(&mut self, backwards: bool) {
        self.update_matches();
        let sel = self.buf.selection().range();
        let Some(s) = &mut self.search else { return };
        s.current = find::nearest(&s.matches, if backwards { sel.start } else { sel.end }, backwards);
        self.show_match();
    }

    /// Replaces the selected match and selects the next one. When the
    /// selection is not on a match, only selects the next one.
    pub fn replace_match(&mut self, replacement: &str) {
        self.update_matches();
        let sel = self.buf.selection().range();
        let Some(s) = &self.search else { return };
        let Some(range) = s.current.map(|i| s.matches[i].clone()) else { return };
        if range != sel {
            return self.find_step(false);
        }
        let replacement = find::expand(self.buf.text(), range.clone(), &s.query, replacement, s.opts);
        self.buf.replace(range.clone(), &replacement, EditKind::Other);
        self.buf.break_undo_group();
        self.update_matches();
        if let Some(s) = &mut self.search {
            s.current = find::nearest(&s.matches, range.start + replacement.len(), false);
        }
        self.show_match();
    }

    /// Replaces every match; returns how many.
    pub fn replace_all(&mut self, replacement: &str) -> usize {
        let Some(s) = &self.search else { return 0 };
        let n = find::replace_all(&mut self.buf, &s.query.clone(), replacement, s.opts);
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
        let rev = self.buf.revision();
        let from = self.buf.selection().range().start;
        let Some(s) = &mut self.search else { return };
        if s.rev != rev {
            s.matches = find::find_all(self.buf.text(), &s.query, s.opts);
            s.current = find::nearest(&s.matches, from, false);
            s.rev = rev;
        }
    }

    /// Selects the current match (in the buffer: focus stays in the find
    /// bar) and scrolls it into view.
    fn show_match(&mut self) {
        if let Some(range) = self.search.as_ref().and_then(|s| Some(s.matches[s.current?].clone())) {
            self.buf.set_selection(Selection::new(range.start, range.end));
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
        outline::current(outline, self.buf.selection().head)
    }

    /// Words a reader sees in the selection, its markup left out.
    fn selected_word_count(&self) -> usize {
        let range = self.buf.selection().range();
        if range.is_empty() {
            return 0;
        }
        let part = rinee_core::parse(&self.buf.text()[range]);
        rinee_core::ast::word_count(&rinee_core::ast::readable_text(&part))
    }

    /// Tells the listener when the caret moved into another section or the
    /// selection's word count changed.
    fn notify_selection(&mut self) {
        self.parse();
        let outline = outline::outline(&self.doc, &self.numbering);
        if self.section(&outline) != self.section.get() || self.selected_word_count() != self.selected_words.get() {
            self.notify();
        }
    }

    fn notify(&self) {
        if let Some(f) = &self.on_status {
            // As a reader counts them: without the markup.
            let text = rinee_core::ast::readable_text(&self.doc);
            let outline = outline::outline(&self.doc, &self.numbering);
            let section = self.section(&outline);
            self.section.set(section);
            let selected_words = self.selected_word_count();
            self.selected_words.set(selected_words);
            let completion =
                self.completion.as_ref().map(|c| CompletionStatus { items: c.items.clone(), selected: c.selected });
            f(Status {
                completion,
                selected_words,
                outline,
                section,
                words: rinee_core::ast::word_count(&text),
                chars: text.chars().filter(|&c| c != '\n').count(),
                dirty: self.is_dirty(),
                path: self.doc_path.clone(),
                find: self
                    .search
                    .as_ref()
                    .map_or_else(FindStatus::default, |s| FindStatus { current: s.current, total: s.matches.len() }),
            });
        }
    }

    // ---- rendering ----

    fn parse(&mut self) {
        if self.parsed_rev != Some(self.buf.revision()) {
            self.doc = rinee_core::parse(self.buf.text());
            self.parsed_rev = Some(self.buf.revision());
            let numbering = refs::numbering(&self.doc);
            // What references read as may have changed anywhere. (Block
            // numbers are part of each piece's cache key.)
            let (new, old) = (&numbering.footnotes, &self.numbering.footnotes);
            let renumbered = new.len() != old.len() || new.iter().any(|(k, v)| old.get(k).map(|o| o.0) != Some(v.0));
            if numbering.targets != self.numbering.targets || numbering.cites != self.numbering.cites || renumbered {
                self.piece_cache.clear();
            } else if numbering.footnotes != self.numbering.footnotes {
                // Only a note's text changed: redraw what refers to notes.
                self.piece_cache.retain(|k, _| !k.1.contains("[^") && !k.1.contains("^["));
            }
            self.numbering = numbering;
            let anchors = outline::anchors(&self.doc);
            // A heading renamed anywhere changes which links reach one.
            if anchors != self.anchors {
                self.piece_cache.clear();
                self.anchors = anchors;
            }
            let link_defs: Vec<(String, String)> = (self.doc.blocks.iter())
                .filter_map(|b| match &b.kind {
                    rinee_core::ast::BlockKind::LinkDef { label, url } => Some((label.clone(), url.clone())),
                    _ => None,
                })
                .collect();
            // A definition changed anywhere changes what links elsewhere are.
            if link_defs != self.link_defs {
                self.piece_cache.clear();
                self.link_defs = link_defs;
            }
        }
    }

    /// Re-renders the view; returns whether DOM nodes were replaced (which
    /// invalidates the DOM selection).
    fn render(&mut self) -> bool {
        self.parse();
        let lookup = Lookup {
            math: &self.math,
            diagrams: &self.diagrams,
            images: &self.images,
            numbering: &self.numbering,
            missing_math: Default::default(),
            missing_diagrams: Default::default(),
            missing_images: Default::default(),
            uncited: &self.citations.missing,
            anchors: &self.anchors,
        };
        let text = self.buf.text();
        let sel = if self.source_mode { 0..text.len() } else { self.buf.selection().range() };
        let pieces = html::layout(text, &self.doc);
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
                self.numbering.blocks.range(piece.span.clone()).map(|(_, n)| n.clone()).collect();
            let key = (kind, text[piece.span.clone()].to_owned(), html::selection_key(piece, &sel), numbers);
            // A table of contents shows headings from anywhere: drawn anew.
            let contents = matches!(piece.kind, html::PieceKind::Block(i)
                if matches!(self.doc.blocks[i].kind, rinee_core::ast::BlockKind::Contents));
            if contents {
                let html = html::render_piece(text, &self.doc, piece, sel.clone(), &lookup);
                new_view.push(ViewBlock { span: piece.span.clone(), html });
                continue;
            }
            let html = match self.piece_cache.remove(&key) {
                Some(h) => h,
                None => html::render_piece(text, &self.doc, piece, sel.clone(), &lookup),
            };
            cache.insert(key, html.clone());
            new_view.push(ViewBlock { span: piece.span.clone(), html });
        }
        self.piece_cache = cache;
        let missing_math = lookup.missing_math.into_inner();
        let missing_diagrams = lookup.missing_diagrams.into_inner();
        let missing_images = lookup.missing_images.into_inner();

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
        let changed = replaced;
        self.view = new_view;
        // An empty document shows a placeholder.
        let _ = self.root.toggle_attribute_with_force("data-empty", self.buf.text().is_empty());
        self.fetch(missing_math, missing_images);
        self.fetch_diagrams(missing_diagrams);
        self.paint_search();
        changed
    }

    /// Requests formulas and images the view is waiting for.
    fn fetch(&mut self, math: Vec<(String, bool)>, images: Vec<String>) {
        if !tauri::available() {
            return;
        }
        for key in math {
            if self.math.contains_key(&key) {
                continue;
            }
            self.math.insert(key.clone(), Res::Pending);
            let me = self.me.clone();
            wasm_bindgen_futures::spawn_local(async move {
                #[derive(Serialize)]
                struct Args<'a> {
                    math: &'a str,
                    display: bool,
                }
                let r: Result<String, String> =
                    tauri::invoke("render_math", &Args { math: &key.0, display: key.1 }).await;
                if let Some(ed) = me.upgrade() {
                    let mut ed = ed.borrow_mut();
                    ed.math.insert(key, r.map_or_else(Res::Failed, Res::Ready));
                    ed.refresh();
                }
            });
        }
        for url in images {
            if self.images.contains_key(&url) {
                continue;
            }
            self.images.insert(url.clone(), Res::Pending);
            let me = self.me.clone();
            let doc_path = self.doc_path.clone();
            wasm_bindgen_futures::spawn_local(async move {
                #[derive(Serialize)]
                #[serde(rename_all = "camelCase")]
                struct Args<'a> {
                    doc_path: Option<&'a str>,
                    url: &'a str,
                }
                let r: Result<String, String> =
                    tauri::invoke("image_src", &Args { doc_path: doc_path.as_deref(), url: &url }).await;
                if let Some(ed) = me.upgrade() {
                    let mut ed = ed.borrow_mut();
                    ed.images.insert(url, r.map_or_else(Res::Failed, Res::Ready));
                    ed.refresh();
                }
            });
        }
    }

    /// Requests the diagrams the view is waiting for, drawn by the app.
    fn fetch_diagrams(&mut self, codes: Vec<String>) {
        if !tauri::available() {
            return;
        }
        for code in codes {
            if self.diagrams.contains_key(&code) {
                continue;
            }
            self.diagrams.insert(code.clone(), Res::Pending);
            let me = self.me.clone();
            wasm_bindgen_futures::spawn_local(async move {
                #[derive(Serialize)]
                struct Args<'a> {
                    code: &'a str,
                }
                let r: Result<String, String> = tauri::invoke("render_diagram", &Args { code: &code }).await;
                if let Some(ed) = me.upgrade() {
                    let mut ed = ed.borrow_mut();
                    if ed.diagrams.len() >= 200 {
                        ed.diagrams.clear();
                    }
                    ed.diagrams.insert(code, r.map_or_else(Res::Failed, Res::Ready));
                    ed.refresh();
                }
            });
        }
    }

    /// Re-renders after a resource arrived, keeping the caret.
    fn refresh(&mut self) {
        // Pieces showing the resource were cached without it.
        self.piece_cache.clear();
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
        let (Some(an), Some(fo)) = (sel.anchor_node(), sel.focus_node()) else { return false };
        let (starts, root) = self.map();
        let map = dom::Map { root, blocks: &self.elems, starts: &starts };
        let (Some(a), Some(h)) = (map.to_source(&an, sel.anchor_offset()), map.to_source(&fo, sel.focus_offset()))
        else {
            return false;
        };
        // Next to hidden syntax, one DOM position stands for several source
        // positions: keep the one on the side the caret came from.
        let prev = self.buf.selection();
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
            let text = self.buf.text();
            let ((s_node, s_pos), (e_node, e_pos)) = if ra <= rh { ((&an, a), (&fo, h)) } else { ((&fo, h), (&an, a)) };
            let lo = map.hidden_extent(s_node, s_pos).0;
            let hi = map.hidden_extent(e_node, e_pos).1;
            if text[..lo].trim().is_empty() && text[hi..].trim().is_empty() {
                (ra, rh) = if ra <= rh { (0, text.len()) } else { (text.len(), 0) };
            }
        }
        self.selection_resolved = (ra, rh) != (a, h);
        self.buf.set_selection(Selection::new(ra, rh));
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
        let sel = self.buf.selection();
        let (Some(a), Some(h)) = (self.dom_point(sel.anchor), self.dom_point(sel.head)) else { return };
        if let Some(s) = web_sys::window().unwrap().get_selection().ok().flatten() {
            let _ = s.set_base_and_extent(&a.0, a.1, &h.0, h.1);
        }
        self.dom_selection.replace(dom_selection());
    }

    fn scroll_to_caret(&self) {
        if let Some(rect) = caret_rect() {
            self.scroll_into_view(rect);
        }
    }

    // ---- reference completion ----

    /// Offers labels when the caret ends a reference being typed, headings
    /// when it ends a `#` link, and emoji when it ends a `:shortcode`.
    fn update_completion(&mut self) {
        let sel = self.buf.selection();
        self.parse();
        // A link's path being typed: list the documents nearby, once.
        let typed = sel.is_empty().then(|| edit::path_prefix(self.buf.text(), &self.doc, sel.head)).flatten();
        let dir = self.doc_path.as_deref().and_then(|p| p.rsplit_once(['/', '\\'])).map(|(d, _)| d.to_owned());
        match (dir, typed) {
            (Some(dir), Some((_, images))) => self.fetch_nearby(dir, images),
            _ => self.nearby = None,
        }
        let text = self.buf.text();
        let found = sel.is_empty().then(|| {
            let reference = edit::reference_prefix(text, &self.doc, sel.head).map(|r| {
                let items = refs::suggestions(&self.numbering.targets, &self.citations.available, &text[r.clone()]);
                (r, items)
            });
            // After `](#`, the headings a link can go to.
            reference
                .or_else(|| {
                    let r = edit::anchor_prefix(text, &self.doc, sel.head)?;
                    let items = outline::anchor_suggestions(&self.doc, &text[r.clone()]);
                    Some((r, items))
                })
                .or_else(|| {
                    let (r, images) = edit::path_prefix(text, &self.doc, sel.head)?;
                    let (dir, listed, Some(paths)) = self.nearby.as_ref()? else { return None };
                    if *listed != images {
                        return None;
                    }
                    let others: Vec<String> =
                        paths.iter().filter(|p| Some(p.as_str()) != self.doc_path.as_deref()).cloned().collect();
                    Some((r.clone(), rinee_core::quick_open::link_suggestions(&text[r], &others, dir)))
                })
                .or_else(|| {
                    let r = edit::fence_language_prefix(text, sel.head)?;
                    Some((r.clone(), rinee_core::highlight::language_suggestions(&text[r])))
                })
                .or_else(|| {
                    // Replaced, colon and all, by the emoji itself.
                    let r = edit::emoji_prefix(text, &self.doc, sel.head)?;
                    Some((r.clone(), rinee_core::emoji::suggestions(&text[r.start + 1..r.end])))
                })
        });
        self.completion = found.flatten().and_then(|(range, items)| {
            let prefix = &self.buf.text()[range.clone()];
            // Nothing to offer, or the label is complete.
            if items.is_empty() || items.iter().any(|(l, _)| l == prefix) {
                return None;
            }
            let selected = self.completion.as_ref().filter(|c| c.range.start == range.start).map_or(0, |c| c.selected);
            Some(Completion { selected: selected.min(items.len() - 1), range, items })
        });
    }

    /// Lists the documents (or pictures) under `dir` for address
    /// completion, unless listed (or being listed) already.
    fn fetch_nearby(&mut self, dir: String, images: bool) {
        if !tauri::available() || self.nearby.as_ref().is_some_and(|(d, i, _)| *d == dir && *i == images) {
            return;
        }
        self.nearby = Some((dir.clone(), images, None));
        let me = self.me.clone();
        wasm_bindgen_futures::spawn_local(async move {
            #[derive(Serialize)]
            struct Args<'a> {
                dir: &'a str,
            }
            let command = if images { "images_under" } else { "documents_under" };
            let paths: Vec<String> = tauri::invoke(command, &Args { dir: &dir }).await.unwrap_or_default();
            if let Some(ed) = me.upgrade() {
                let mut ed = ed.borrow_mut();
                // Still wanted: the address is still being typed.
                if ed.nearby.as_ref().is_some_and(|(d, i, _)| *d == dir && *i == images) {
                    ed.nearby = Some((dir, images, Some(paths)));
                    ed.update_completion();
                    ed.notify();
                }
            }
        });
    }

    /// Completes the reference being typed with suggestion `i`.
    pub fn accept_completion(&mut self, i: usize) {
        let Some(c) = self.completion.take() else { return };
        let Some((label, _)) = c.items.get(i) else { return };
        let caret = c.range.start + label.len();
        self.buf.replace_with_selection(c.range, label, Selection::caret(caret), EditKind::Other);
        self.render();
        self.apply_selection();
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

    /// Scrolls the editor so `rect` is visible with some margin, or to the
    /// middle in typewriter mode.
    fn scroll_into_view(&self, rect: web_sys::DomRect) {
        let Some(scroller) = self.root.parent_element() else { return };
        let view = scroller.get_bounding_client_rect();
        if self.typewriter {
            let off = (rect.top() + rect.bottom()) / 2.0 - (view.top() + view.bottom()) / 2.0;
            scroller.set_scroll_top(scroller.scroll_top() + off as i32);
            return;
        }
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
        match kind.as_str() {
            "insertText" | "insertReplacementText" => {
                let data = e.data().or_else(|| e.data_transfer().and_then(|d| d.get_data("text/plain").ok()));
                let Some(data) = data else { return };
                match target.filter(|_| kind == "insertReplacementText") {
                    Some(r) => self.buf.replace(r, &data, EditKind::Other),
                    None => {
                        if !(self.pair_brackets && edit::type_bracket(&mut self.buf, &data)) {
                            self.buf.insert(&data);
                        }
                    }
                }
            }
            "insertParagraph" | "insertLineBreak" => {
                self.parse();
                edit::newline(&mut self.buf, &self.doc, kind == "insertLineBreak");
            }
            "deleteContentBackward" | "deleteContentForward" if !self.buf.selection().is_empty() => {
                self.parse();
                let r = edit::widen_deletion(&self.doc, self.buf.selection().range());
                let start = r.start;
                self.buf.replace_with_selection(r, "", Selection::caret(start), EditKind::Other);
            }
            "deleteContentBackward" => {
                if !(self.pair_brackets && edit::delete_pair(&mut self.buf)) {
                    self.buf.delete_backward();
                }
            }
            "deleteContentForward" => self.buf.delete_forward(),
            k if k.starts_with("delete") => match target {
                Some(r) if !r.is_empty() => {
                    self.parse();
                    let r = edit::widen_deletion(&self.doc, r);
                    let start = r.start;
                    self.buf.replace_with_selection(r, "", Selection::caret(start), EditKind::Other);
                }
                _ if k.contains("Backward") => self.buf.delete_backward(),
                _ => self.buf.delete_forward(),
            },
            "insertFromDrop" => {
                if let Some(text) = e.data_transfer().and_then(|d| d.get_data("text/plain").ok()) {
                    edit::paste(&mut self.buf, &text);
                }
            }
            "historyUndo" => {
                self.buf.undo();
            }
            "historyRedo" => {
                self.buf.redo();
            }
            "formatBold" => edit::toggle_wrap(&mut self.buf, "**", "**"),
            "formatItalic" => edit::toggle_wrap(&mut self.buf, "*", "*"),
            "formatStrikeThrough" => edit::toggle_wrap(&mut self.buf, "~~", "~~"),
            // From the system's Font menu (the right click's, too), as
            // Format's own items write them.
            "formatUnderline" => edit::toggle_wrap(&mut self.buf, "<u>", "</u>"),
            "formatSubscript" => edit::toggle_wrap(&mut self.buf, "~", "~"),
            "formatSuperscript" => edit::toggle_wrap(&mut self.buf, "^", "^"),
            _ => return,
        }
        self.after_edit();
    }

    fn on_composition_start(&mut self) {
        self.sync_selection();
        self.composing = Some(self.buf.selection());
    }

    fn commit_composition(&mut self, data: &str) {
        let Some(sel) = self.composing.take() else { return };
        // The browser edited the DOM during composition: rebuild what it touched.
        self.invalidate(sel.range().start, sel.range().end);
        self.buf.set_selection(sel);
        if !data.is_empty() || !sel.is_empty() {
            self.buf.replace(sel.range(), data, EditKind::Other);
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

    fn on_keydown(&mut self, e: &KeyboardEvent) {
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
        let cmd = e.meta_key() || e.ctrl_key();
        if key == "Tab" && !cmd && !e.alt_key() {
            e.prevent_default();
            self.sync_selection();
            self.parse();
            if edit::indent(&mut self.buf, &self.doc, e.shift_key()) {
                self.after_edit();
            }
            return;
        }
        // Enter here rather than by its input event: WebKit reports Shift+Enter
        // as a new paragraph, losing the line break it asks for.
        if key == "Enter" && !cmd {
            e.prevent_default();
            self.sync_selection();
            self.parse();
            edit::newline(&mut self.buf, &self.doc, e.shift_key());
            self.after_edit();
            return;
        }
        // The Mac's Ctrl+K and Ctrl+Y, which WebKit takes for a one-character
        // delete and ignores.
        if e.ctrl_key() && !e.meta_key() && !e.alt_key() && !e.shift_key() && is_mac() {
            match key.as_str() {
                "k" => {
                    e.prevent_default();
                    self.sync_selection();
                    self.parse();
                    self.killed = edit::kill_line(&mut self.buf, &self.doc);
                    self.after_edit();
                    return;
                }
                "y" => {
                    e.prevent_default();
                    self.sync_selection();
                    if !self.killed.is_empty() {
                        let killed = self.killed.clone();
                        self.buf.insert(&killed);
                        self.after_edit();
                    }
                    return;
                }
                _ => {}
            }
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
            ("u", false) => {
                self.format(Format::Underline);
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
        if !self.sync_selection() {
            return;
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
        // Moving away from the reference being typed closes its completion.
        let head = self.buf.selection();
        if self.completion.as_ref().is_some_and(|c| !head.is_empty() || head.head != c.range.end) {
            self.close_completion();
        }
        self.notify_selection();
    }

    fn on_pointer_up(&mut self) {
        self.pointer_down = false;
        if self.sync_selection() && (self.render() || self.selection_resolved) {
            self.apply_selection();
        }
        self.notify_selection();
    }

    fn on_click(&mut self, e: &MouseEvent) {
        let Some(target) = e.target().and_then(|t| t.dyn_into::<Element>().ok()) else { return };
        // A table of contents' entry goes to its heading.
        if let Some(k) = target.closest(".toc-item").ok().flatten().and_then(|i| i.get_attribute("data-toc"))
            && let Ok(k) = k.parse::<usize>()
        {
            self.parse();
            let start = (self.doc.blocks.iter())
                .filter(|b| matches!(b.kind, rinee_core::ast::BlockKind::Heading { .. }))
                .nth(k)
                .map(|b| b.span.start);
            if let Some(start) = start {
                self.go_to(start + heading_marks(&self.buf.text()[start..]));
            }
            return;
        }
        // Cmd/Ctrl+click follows links.
        if (e.meta_key() || e.ctrl_key())
            && let Some(link) = target.closest("[data-href]").ok().flatten()
            && let Some(url) = link.get_attribute("data-href")
        {
            e.prevent_default();
            if url.starts_with('#') {
                // A link within the document goes to its heading's text.
                self.parse();
                if let Some(start) = outline::anchor_target(&self.doc, &url) {
                    self.go_to(start + heading_marks(&self.buf.text()[start..]));
                }
                return;
            }
            wasm_bindgen_futures::spawn_local(async move { tauri::open_url(&url).await });
            return;
        }
        // Clicking a task box toggles it.
        if target.class_list().contains("task")
            && let Some(o) = target.get_attribute("data-o").and_then(|v| v.parse::<usize>().ok())
            && let Some(base) = {
                let (starts, root) = self.map();
                dom::Map { root, blocks: &self.elems, starts: &starts }.block_base(&target)
            }
        {
            let start = base + o;
            let marker = target.text_content().unwrap_or_default();
            if let Some(p) = marker.find('[') {
                let at = start + p + 1;
                let done = marker[p + 1..].starts_with(['x', 'X']);
                let keep = self.buf.selection();
                self.buf.replace_with_selection(at..at + 1, if done { " " } else { "x" }, keep, EditKind::Other);
                self.after_edit();
            }
        }
    }

    /// The selected source text.
    pub fn selected_text(&mut self) -> String {
        self.sync_selection();
        self.buf.text()[self.buf.selection().range()].to_owned()
    }

    /// A diagram's SVG, if the editor has already drawn it.
    pub fn rendered_diagram(&self, code: &str) -> Option<String> {
        match self.diagrams.get(code) {
            Some(Res::Ready(svg)) => Some(svg.clone()),
            _ => None,
        }
    }

    /// A formula's SVG, if the editor has already rendered it.
    pub fn rendered_math(&self, math: &str, display: bool) -> Option<String> {
        match self.math.get(&(math.to_owned(), display)) {
            Some(Res::Ready(svg)) => Some(svg.clone()),
            _ => None,
        }
    }

    /// Copies the selection, or the whole document when nothing is
    /// selected, as formatted text for mail and word processors (with
    /// the Markdown as plain text). False when the copy failed.
    /// The citations rich copies use.
    /// Keys it lacks are marked in the text.
    pub fn set_citations(&mut self, citations: rinee_core::export::Citations) {
        let remark = citations.missing != self.citations.missing;
        self.citations = citations;
        if remark {
            self.refresh();
        }
    }

    /// Copies the selection, or the whole document, as formatted text.
    /// When the webview won't copy (WebKit only copies in a user gesture,
    /// which a menu command sent to the page isn't), gives back the HTML
    /// and text to put on the clipboard another way. With `as_code`, the
    /// HTML goes as plain text, its source (Copy as HTML Code), with
    /// images at their own paths.
    pub fn copy_rich(ed: &Handle, as_code: bool) -> Result<(), (String, String)> {
        let root = {
            let mut ed = ed.borrow_mut();
            let range = {
                ed.sync_selection();
                ed.buf.selection().range()
            };
            ed.parse();
            // Pasted elsewhere, a path from the document finds nothing:
            // images go as the data the editor shows.
            let images = |url: &str| match ed.images.get(url) {
                Some(Res::Ready(src)) if !as_code => Some(src.clone()),
                _ => None,
            };
            let (html, text) = if range.is_empty() {
                (rinee_core::export::to_html_cited(&ed.doc, &ed.citations, &images), ed.buf.text().to_owned())
            } else {
                let text = ed.buf.text()[range.clone()].to_owned();
                let part = rinee_core::parse(&text);
                (rinee_core::export::to_html_part_cited(&ed.doc, range.start, &part, &ed.citations, &images), text)
            };
            ed.rich_copy = Some(if as_code { (String::new(), html) } else { (format!("{RINEE_HTML}{html}"), text) });
            ed.root.clone()
        };
        // Copying fires the copy event, which needs the editor unborrowed.
        let _ = root.focus();
        let document: JsValue = web_sys::window().unwrap().document().unwrap().into();
        let copied = js_sys::Reflect::get(&document, &"execCommand".into())
            .ok()
            .and_then(|f| f.dyn_into::<js_sys::Function>().ok())
            .and_then(|f| f.call1(&document, &"copy".into()).ok())
            .is_some_and(|r| r.is_truthy());
        // Left over when the event never came.
        match ed.borrow_mut().rich_copy.take() {
            None if copied => Ok(()),
            None => Err((String::new(), String::new())),
            Some(left) => Err(left),
        }
    }

    fn on_copy(&mut self, e: &ClipboardEvent, cut: bool) {
        if let Some((html, text)) = self.rich_copy.take() {
            e.prevent_default();
            if let Some(dt) = e.clipboard_data() {
                if !html.is_empty() {
                    let _ = dt.set_data("text/html", &html);
                }
                let _ = dt.set_data("text/plain", &text);
            }
            return;
        }
        self.sync_selection();
        if self.buf.selection().is_empty() {
            return;
        }
        // All of a bold word's text is the bold word: its hidden markers
        // come along, so it pastes bold and leaves no empty `****`.
        self.parse();
        let r = edit::widen_deletion(&self.doc, self.buf.selection().range());
        let text = self.buf.text()[r.clone()].to_owned();
        e.prevent_default();
        if let Some(dt) = e.clipboard_data() {
            let _ = dt.set_data("text/plain", &text);
        }
        if cut {
            let start = r.start;
            self.buf.replace_with_selection(r, "", Selection::caret(start), EditKind::Other);
            self.after_edit();
        }
    }

    /// Text dropped at a point of the window: moved there from this editor
    /// (copied with `copy`), or put there from elsewhere. In the app the
    /// window takes the drop, and the page learns of it afterwards.
    pub fn drop_text_at(&mut self, x: f64, y: f64, text: &str, copy: bool) {
        let dragging = self.dragging.take();
        let Some(to) = self.source_at_point(x, y) else { return };
        self.parse();
        match dragging {
            Some(from) => edit::move_text(&mut self.buf, &self.doc, from, to, copy),
            None if !text.is_empty() => edit::drop_text(&mut self.buf, to, text),
            None => return,
        }
        self.after_edit();
    }

    /// The source position under a point of the window.
    fn source_at_point(&self, x: f64, y: f64) -> Option<usize> {
        let (node, offset) = dom::point_at(x, y)?;
        let (starts, root) = self.map();
        dom::Map { root, blocks: &self.elems, starts: &starts }.to_source(&node, offset)
    }

    fn on_paste(&mut self, e: &ClipboardEvent) {
        e.prevent_default();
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
        self.parse();
        let html = data.get_data("text/html").unwrap_or_default();
        let text = if edit::takes_formatting(&self.doc, self.buf.selection().range().start) {
            let markdown = (!html.is_empty()).then(|| pasted_markdown(&html)).flatten();
            // Plain text's LaTeX math, from an AI chat, say, in rinee's form.
            markdown.or_else(|| rinee_core::paste::latex_text(&text)).unwrap_or(text)
        } else {
            text
        };
        edit::paste(&mut self.buf, &text);
        self.after_edit();
    }
}

/// Marks HTML rinee put on the clipboard, whose plain text is the Markdown.
const RINEE_HTML: &str = "<meta name=\"generator\" content=\"rinee\">";

/// Markdown for pasted HTML that carries formatting; None when its plain
/// text is the better paste.
fn pasted_markdown(html: &str) -> Option<String> {
    use rinee_core::paste;
    // A template parses without running scripts or loading images.
    let template: web_sys::HtmlTemplateElement =
        web_sys::window()?.document()?.create_element("template").ok()?.dyn_into().ok()?;
    template.set_inner_html(html);
    let nodes = paste_nodes(&template.content());
    let ours = nodes.iter().any(|n| {
        matches!(n, paste::Node::Element { tag, attrs, .. }
            if tag == "meta" && attrs.iter().any(|(k, v)| k == "content" && v == "rinee"))
    });
    if ours || !paste::has_formatting(&nodes) {
        return None;
    }
    Some(paste::to_markdown(&nodes)).filter(|m| !m.trim().is_empty())
}

fn paste_nodes(parent: &web_sys::Node) -> Vec<rinee_core::paste::Node> {
    use rinee_core::paste::Node;
    const ATTRS: [&str; 11] =
        ["href", "src", "alt", "start", "class", "style", "name", "content", "alttext", "encoding", "display"];
    let list = parent.child_nodes();
    (0..list.length())
        .filter_map(|i| list.get(i))
        .filter_map(|n| match n.node_type() {
            web_sys::Node::TEXT_NODE => Some(Node::Text(n.text_content().unwrap_or_default())),
            web_sys::Node::ELEMENT_NODE => {
                let el: &web_sys::Element = n.unchecked_ref();
                let attrs = ATTRS.iter().filter_map(|a| el.get_attribute(a).map(|v| ((*a).to_owned(), v))).collect();
                Some(Node::Element { tag: el.local_name().to_lowercase(), attrs, children: paste_nodes(&n) })
            }
            _ => None,
        })
        .collect()
}

/// Looks up rendered resources, noting which are missing.
struct Lookup<'a> {
    math: &'a HashMap<(String, bool), Res>,
    diagrams: &'a HashMap<String, Res>,
    images: &'a HashMap<String, Res>,
    numbering: &'a refs::Numbering,
    missing_math: RefCell<Vec<(String, bool)>>,
    missing_diagrams: RefCell<Vec<String>>,
    missing_images: RefCell<Vec<String>>,
    /// Cited keys the bibliography lacks.
    uncited: &'a [String],
    anchors: &'a std::collections::HashSet<String>,
}

impl Resources for Lookup<'_> {
    fn number(&self, start: usize) -> Option<String> {
        self.numbering.blocks.get(&start).cloned()
    }

    fn has_anchor(&self, anchor: &str) -> bool {
        self.anchors.contains(anchor)
    }

    fn reference(&self, label: &str) -> RefTarget {
        match self.numbering.targets.get(label) {
            Some(t) => RefTarget::Text(t.text.clone()),
            None if self.uncited.iter().any(|k| k == label) => RefTarget::Uncited,
            // A citation.
            None if self.numbering.cites => RefTarget::Unknown,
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

    fn math_svg(&self, math: &str, display: bool) -> Option<String> {
        let key = (math.to_owned(), display);
        match self.math.get(&key) {
            Some(Res::Ready(svg)) => Some(svg.clone()),
            Some(_) => None,
            None => {
                self.missing_math.borrow_mut().push(key);
                None
            }
        }
    }

    fn math_error(&self, math: &str, display: bool) -> Option<String> {
        match self.math.get(&(math.to_owned(), display)) {
            Some(Res::Failed(error)) => Some(error.clone()),
            _ => None,
        }
    }

    fn diagram_svg(&self, code: &str) -> Option<String> {
        match self.diagrams.get(code) {
            Some(Res::Ready(svg)) => Some(svg.clone()),
            Some(_) => None,
            None => {
                self.missing_diagrams.borrow_mut().push(code.to_owned());
                None
            }
        }
    }

    fn diagram_error(&self, code: &str) -> Option<String> {
        match self.diagrams.get(code) {
            Some(Res::Failed(error)) => Some(error.clone()),
            _ => None,
        }
    }

    fn image_error(&self, url: &str) -> Option<String> {
        match self.images.get(url) {
            Some(Res::Failed(error)) => Some(error.clone()),
            _ => None,
        }
    }

    fn image_src(&self, url: &str) -> Option<String> {
        match self.images.get(url) {
            Some(Res::Ready(src)) => Some(src.clone()),
            Some(_) => None,
            None => {
                self.missing_images.borrow_mut().push(url.to_owned());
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
    listen(&root, "mousedown", move |_: MouseEvent| {
        with(&me, |ed| {
            ed.pointer_down = true;
            ed.key_moved = false;
            ed.dragging = None;
        })
    });
    let me = w.clone();
    listen(&doc, "mouseup", move |_: MouseEvent| with(&me, |ed| ed.on_pointer_up()));
    let me = w.clone();
    listen(&root, "click", move |e: MouseEvent| with(&me, |ed| ed.on_click(&e)));
    let me = w.clone();
    listen(&doc, "selectionchange", move |_: Event| with(&me, |ed| ed.on_selection_change()));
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
            let r = ed.buf.selection().range();
            ed.dragging = (!r.is_empty()).then_some(r);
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

/// Where the caret is on screen. Blocks the editor just created measure
/// at their placeholder height until the next frame, so read this then.
pub fn caret_rect() -> Option<web_sys::DomRect> {
    let s = web_sys::window()?.get_selection().ok()??;
    let range = s.get_range_at(0).ok()?;
    let mut rect = range.get_bounding_client_rect();
    if rect.height() == 0.0
        && let Some(node) = s.focus_node()
        && let Some(el) = node.dyn_ref::<Element>().cloned().or_else(|| node.parent_element())
    {
        rect = el.get_bounding_client_rect();
    }
    Some(rect)
}

/// The length of the `#` marks and spaces opening a heading's `line`.
fn heading_marks(line: &str) -> usize {
    line.len() - line.trim_start_matches('#').trim_start_matches([' ', '\t']).len()
}
