//! The buttons round a drawn table: a handle for the row and column under
//! the pointer, or the caret's, a `+` for another of each, and Edit Source.
//! They lie over the page, and so take no room in it.

use std::cell::Cell;
use std::rc::Rc;

use leptos::prelude::*;
use rinee_core::table_edit::Axis;
use rinee_core::table_edit::ops::Op;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::{Event, MouseEvent};

use crate::app::{editor, show_editor_menu};
use crate::editor::controls::{Controls, Edges};

/// How far the pointer goes before a press on a handle drags it.
const DRAG: f64 = 4.0;
/// How thick the handles and the `+` are, and the line that shows where what
/// is dragged goes.
const THICK: f64 = 16.0;
/// A column's handle, which a caption may be over.
const THIN: f64 = 10.0;
const LINE: f64 = 3.0;

/// A press on a handle.
#[derive(Clone, Copy)]
struct Press {
    axis: Axis,
    /// Where its table starts, and which row or column it is.
    table: usize,
    index: usize,
    at: (f64, f64),
    /// Whether it drags what it is of.
    moved: bool,
}

fn placed(left: f64, top: f64, width: f64, height: f64) -> String {
    format!("left:{left}px;top:{top}px;width:{width}px;height:{height}px")
}

/// Runs `f` on the window's `name` events before anything in the page has
/// them, as long as the app runs.
fn listen_first(name: &str, f: impl FnMut(Event) + 'static) {
    let f = Closure::<dyn FnMut(Event)>::new(f);
    let _ = window().add_event_listener_with_callback_and_bool(name, f.as_ref().unchecked_ref(), true);
    f.forget();
}

/// The pointer over the page, and the row or column it drags.
#[derive(Clone)]
struct Pointer {
    layer: NodeRef<leptos::html::Div>,
    shown: RwSignal<Option<Controls>>,
    /// The line where what is dragged would go.
    line: RwSignal<Option<Edges>>,
    at: Rc<Cell<Option<(f64, f64)>>>,
    press: Rc<Cell<Option<Press>>>,
    /// A drag's release is no click on its handle.
    dragged: Rc<Cell<bool>>,
    /// Whether the controls are drawn again on the next frame.
    due: Rc<Cell<bool>>,
}

impl Pointer {
    fn new() -> Pointer {
        Pointer {
            layer: NodeRef::new(),
            shown: RwSignal::new(None),
            line: RwSignal::new(None),
            at: Rc::default(),
            press: Rc::default(),
            dragged: Rc::default(),
            due: Rc::default(),
        }
    }

    /// Draws the controls again, once a frame.
    fn refresh(&self) {
        if !self.due.replace(true) {
            let this = self.clone();
            request_animation_frame(move || this.draw());
        }
    }

    fn draw(&self) {
        self.due.set(false);
        let (Some((x, y)), Some(ed)) = (self.origin(), editor()) else { return };
        let Ok(ed) = ed.try_borrow() else { return };
        // They stay as they are while one is dragged.
        if self.press.get().is_some() {
            return;
        }
        let last = self.shown.with_untracked(|c| c.as_ref().map(|c| c.start));
        let now = ed.table_controls(self.at.get(), last).map(|c| c.from(x, y));
        if self.shown.with_untracked(|c| *c != now) {
            self.shown.set(now);
        }
    }

    /// The window's place that the controls are laid from.
    fn origin(&self) -> Option<(f64, f64)> {
        let layer = self.layer.get_untracked()?.get_bounding_client_rect();
        Some((layer.left(), layer.top()))
    }

    fn moved(&self, at: (f64, f64)) {
        self.at.set(Some(at));
        let Some(mut p) = self.press.get() else { return self.refresh() };
        let Some(ed) = editor() else { return };
        let mut ed = ed.borrow_mut();
        if !p.moved {
            if (at.0 - p.at.0).hypot(at.1 - p.at.1) < DRAG {
                return;
            }
            p.moved = true;
            self.press.set(Some(p));
            self.dragged.set(true);
            if !ed.lift(p.table, p.axis, p.index) {
                self.press.set(None);
                return;
            }
        }
        let Some((x, y)) = self.origin() else { return };
        self.line.set(ed.drop_at(p.axis, at.0, at.1).map(|(_, edges)| edges.from(x, y)));
    }

    fn released(&self, at: (f64, f64)) {
        let Some(p) = self.press.get() else { return };
        if p.moved
            && let Some(ed) = editor()
        {
            let mut ed = ed.borrow_mut();
            if let Some((before, _)) = ed.drop_at(p.axis, at.0, at.1) {
                ed.place(p.axis, before);
            }
        }
        self.cancel();
    }

    fn cancel(&self) {
        self.press.set(None);
        self.line.set(None);
        self.refresh();
    }

    /// Has the window's events come here, as long as the app runs.
    fn listen(&self) {
        let on = |f: fn(&Pointer)| {
            let this = self.clone();
            move || f(&this)
        };
        let at = |ev: &MouseEvent| (f64::from(ev.client_x()), f64::from(ev.client_y()));
        let this = self.clone();
        let _moves = window_event_listener(leptos::ev::mousemove, move |ev| this.moved(at(&ev)));
        let this = self.clone();
        let _release = window_event_listener(leptos::ev::mouseup, move |ev| this.released(at(&ev)));
        let this = self.clone();
        listen_first("keydown", move |ev| {
            let escape = ev.dyn_ref::<web_sys::KeyboardEvent>().is_some_and(|ev| ev.key() == "Escape");
            if escape && this.press.get().is_some() {
                ev.prevent_default();
                ev.stop_propagation();
                this.cancel();
            }
        });
        // Of the page, or of a wide table in it: it doesn't bubble.
        let refresh = on(Pointer::refresh);
        listen_first("scroll", move |_| refresh());
        let refresh = on(Pointer::refresh);
        let _resize = window_event_listener(leptos::ev::resize, move |_| refresh());
        let cancel = on(Pointer::cancel);
        let _leave = window_event_listener(leptos::ev::blur, move |_| cancel());
        // The editor is there once the page is.
        let this = self.clone();
        Effect::new(move |_| {
            let this = this.clone();
            request_animation_frame(move || {
                if let Some(ed) = editor() {
                    ed.borrow_mut().set_drawn_listener(Rc::new(move || this.refresh()));
                }
            });
        });
    }
}

/// The handle of the row or column under the pointer, or the caret's.
fn handle(axis: Axis, pointer: &Pointer) -> impl IntoView + use<> {
    let shown = pointer.shown;
    let of = move || {
        shown.with(|c| {
            let c = c.as_ref()?;
            let (index, at) = if axis == Axis::Rows { c.row.clone() } else { c.column.clone() }?;
            Some((c.start, index, at, c.table.clone()))
        })
    };
    let style = move || match of() {
        Some((_, _, at, table)) if axis == Axis::Rows => placed(table.left - THICK, at.top, THICK, at.bottom - at.top),
        Some((_, _, at, table)) => placed(at.left, table.top - THIN, at.right - at.left, THIN),
        None => "display:none".to_owned(),
    };
    let label = move || {
        let kind = if axis == Axis::Rows { "row" } else { "column" };
        format!("Select {kind} {}", of().map_or(0, |(_, index, ..)| index + 1))
    };
    let (pressed, clicked) = (pointer.clone(), pointer.dragged.clone());
    view! {
        <button class="table-handle" class:rows=axis == Axis::Rows tabindex="-1" style=style
            aria-label=label title="Click to select, drag to move"
            on:mousedown=move |ev: MouseEvent| {
                // The focus stays in the document.
                ev.prevent_default();
                pressed.dragged.set(false);
                if ev.button() == 0 && !ev.ctrl_key() && let Some((table, index, ..)) = of() {
                    let at = (f64::from(ev.client_x()), f64::from(ev.client_y()));
                    pressed.press.set(Some(Press { axis, table, index, at, moved: false }));
                }
            }
            on:click=move |ev: MouseEvent| {
                if !clicked.replace(false) && let (Some((table, index, ..)), Some(ed)) = (of(), editor()) {
                    ed.borrow_mut().select_at(table, axis, index, ev.shift_key());
                }
            }
            on:contextmenu=move |ev: MouseEvent| {
                ev.prevent_default();
                ev.stop_propagation();
                if let (Some((table, index, ..)), Some(ed)) = (of(), editor()) {
                    let actions = ed.borrow_mut().handle_menu(table, axis, index);
                    show_editor_menu(actions);
                }
            }></button>
    }
}

#[component]
pub fn TableControls() -> impl IntoView {
    let pointer = Pointer::new();
    pointer.listen();
    let Pointer { layer, shown, line, .. } = pointer.clone();
    let rows = handle(Axis::Rows, &pointer);
    let columns = handle(Axis::Columns, &pointer);
    let table = move || shown.with(|c| c.as_ref().map(|c| (c.start, c.table.clone(), c.rows_fixed)));
    let add = move |op: Op, label: &'static str, class: &'static str, at: fn(&Edges) -> String| {
        let style = move || match table() {
            Some((_, edges, false)) => at(&edges),
            _ => "display:none".to_owned(),
        };
        view! {
            <button class=class tabindex="-1" style=style aria-label=label title=label
                on:mousedown=|ev: MouseEvent| ev.prevent_default()
                on:click=move |_| if let (Some((start, ..)), Some(ed)) = (table(), editor()) {
                    ed.borrow_mut().command_at(start, op);
                }>"+"</button>
        }
    };
    let edit_style = move || match table() {
        Some((_, edges, _)) => placed(edges.right, edges.top - THICK, 26.0, THICK),
        None => "display:none".to_owned(),
    };
    let line_style = move || match line.get() {
        Some(e) => placed(e.left, e.top, (e.right - e.left).max(LINE), (e.bottom - e.top).max(LINE)),
        None => "display:none".to_owned(),
    };
    view! {
        <div class="table-controls" node_ref=layer>
            {rows}
            {columns}
            {add(Op::AppendRow, "Add a row", "table-add", |t| placed(t.left, t.bottom, t.right - t.left, THICK))}
            {add(Op::AppendColumn, "Add a column", "table-add", |t| placed(t.right, t.top, THICK, t.bottom - t.top))}
            <button class="table-source" tabindex="-1" style=edit_style aria-label="Edit Source"
                title="Edit Source"
                on:mousedown=|ev: MouseEvent| ev.prevent_default()
                on:click=move |_| if let (Some((start, ..)), Some(ed)) = (table(), editor()) {
                    ed.borrow_mut().source_at(start);
                }>"</>"</button>
            <div class="table-drop" style=line_style></div>
        </div>
    }
}
