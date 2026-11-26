//! The application shell: file commands, menu handling, status bar and the
//! color picker around the editor.

use std::cell::RefCell;
use std::rc::Rc;

use leptos::prelude::*;
use leptos::task::spawn_local;
use rinee_core::Color;
use serde::Serialize;

use crate::editor::{Editor, Format, Handle, Status};
use crate::tauri::{self, Choice};

thread_local! {
    static EDITOR: RefCell<Option<Handle>> = const { RefCell::new(None) };
}

fn editor() -> Option<Handle> {
    EDITOR.with(|e| e.borrow().clone())
}

/// Swatches offered by the color picker.
const SWATCHES: &[(&str, &str)] = &[
    ("Red", "#e03e3e"),
    ("Orange", "#d9730d"),
    ("Yellow", "#dfab01"),
    ("Green", "#0f7b6c"),
    ("Blue", "#0b6e99"),
    ("Purple", "#6940a5"),
    ("Pink", "#ad1a72"),
    ("Brown", "#64473a"),
    ("Gray", "#787774"),
];

#[derive(Clone, Copy)]
struct Ui {
    status: RwSignal<Status>,
    file_name: RwSignal<String>,
    message: RwSignal<Option<String>>,
    picker: RwSignal<bool>,
    busy: RwSignal<bool>,
}

fn file_name(path: Option<&str>) -> String {
    path.and_then(|p| p.rsplit(['/', '\\']).next()).map_or_else(|| "Untitled".to_owned(), str::to_owned)
}

/// Shows the file name and unsaved state in the window title.
fn set_title(ui: Ui, path: Option<&str>, dirty: bool) {
    let name = file_name(path);
    ui.file_name.set(name.clone());
    let title = format!("{}{name} — rinee", if dirty { "• " } else { "" });
    spawn_local(async move {
        #[derive(Serialize)]
        struct Args {
            title: String,
        }
        let _: Result<(), _> = tauri::invoke("set_title", &Args { title }).await;
    });
}

fn flash(ui: Ui, text: String) {
    ui.message.set(Some(text.clone()));
    set_timeout(
        move || {
            if ui.message.get_untracked().as_deref() == Some(&text) {
                ui.message.set(None);
            }
        },
        std::time::Duration::from_secs(4),
    );
}

async fn open_path(path: String) {
    #[derive(Serialize)]
    struct Args {
        path: String,
    }
    #[derive(serde::Deserialize)]
    struct Opened {
        path: String,
        text: String,
    }
    match tauri::invoke::<_, Opened>("read_file", &Args { path }).await {
        Ok(f) => {
            if let Some(ed) = editor() {
                ed.borrow_mut().load(&f.text, Some(f.path));
                ed.borrow().focus();
            }
        }
        Err(e) => tauri::show_error("Cannot open file", &e).await,
    }
}

/// Saves; asks for a path when there is none or `save_as`. True on success.
async fn save(save_as: bool) -> bool {
    let Some(ed) = editor() else { return false };
    let (text, current) = {
        let ed = ed.borrow();
        (ed.text().to_owned(), ed.path().map(str::to_owned))
    };
    let path = match current.filter(|_| !save_as) {
        Some(p) => p,
        None => {
            let default = current_default_name(".md");
            match tauri::pick_save(tauri::MARKDOWN, Some(default), "Save Document").await {
                Some(p) => p,
                None => return false,
            }
        }
    };
    #[derive(Serialize)]
    struct Args<'a> {
        path: &'a str,
        text: &'a str,
    }
    match tauri::invoke::<_, ()>("write_file", &Args { path: &path, text: &text }).await {
        Ok(()) => {
            ed.borrow_mut().mark_saved(text, path);
            true
        }
        Err(e) => {
            tauri::show_error("Cannot save", &e).await;
            false
        }
    }
}

/// A default file name next to the document, with `ext`.
fn current_default_name(ext: &str) -> String {
    let path = editor().and_then(|e| e.borrow().path().map(str::to_owned));
    match path {
        Some(p) => match p.rfind('.') {
            Some(dot) if dot > p.rfind(['/', '\\']).map_or(0, |s| s + 1) => format!("{}{ext}", &p[..dot]),
            _ => format!("{p}{ext}"),
        },
        None => format!("Untitled{ext}"),
    }
}

/// Resolves unsaved changes before they would be lost; false to abort.
async fn confirm_discard() -> bool {
    let Some(ed) = editor() else { return true };
    let (dirty, name) = {
        let ed = ed.borrow();
        (ed.is_dirty(), file_name(ed.path()))
    };
    if !dirty {
        return true;
    }
    match tauri::ask_unsaved(&name).await {
        Choice::Save => save(false).await,
        Choice::Discard => true,
        Choice::Cancel => false,
    }
}

async fn export_pdf(ui: Ui) {
    let Some(ed) = editor() else { return };
    let Some(out) = tauri::pick_save(tauri::PDF, Some(current_default_name(".pdf")), "Export PDF").await else {
        return;
    };
    let (markdown, doc_path) = {
        let ed = ed.borrow();
        (ed.text().to_owned(), ed.path().map(str::to_owned))
    };
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Args {
        markdown: String,
        doc_path: Option<String>,
        out_path: String,
    }
    ui.busy.set(true);
    let result: Result<Vec<String>, String> =
        tauri::invoke("export_pdf", &Args { markdown, doc_path, out_path: out.clone() }).await;
    ui.busy.set(false);
    match result {
        Ok(warnings) if warnings.is_empty() => flash(ui, format!("Exported {}", file_name(Some(&out)))),
        Ok(warnings) => flash(ui, format!("Exported with {} warning(s): {}", warnings.len(), warnings.join("; "))),
        Err(e) => tauri::show_error("PDF export failed", &e).await,
    }
}

fn on_menu(ui: Ui, id: &str) {
    let Some(ed) = editor() else { return };
    let fmt = |f: Format| ed.borrow_mut().format(f);
    match id {
        "new" => spawn_local(async move {
            if confirm_discard().await
                && let Some(ed) = editor()
            {
                ed.borrow_mut().load("", None);
                ed.borrow().focus();
                }
        }),
        "open" => spawn_local(async move {
            if confirm_discard().await
                && let Some(path) = tauri::pick_open(tauri::MARKDOWN).await
            {
                open_path(path).await;
            }
        }),
        "save" => spawn_local(async move {
            save(false).await;
        }),
        "save_as" => spawn_local(async move {
            save(true).await;
        }),
        "export_pdf" => spawn_local(export_pdf(ui)),
        "undo" => ed.borrow_mut().undo(),
        "redo" => ed.borrow_mut().redo(),
        "bold" => fmt(Format::Bold),
        "italic" => fmt(Format::Italic),
        "strike" => fmt(Format::Strike),
        "highlight" => fmt(Format::Highlight),
        "code" => fmt(Format::Code),
        "math" => fmt(Format::Math),
        "link" => fmt(Format::Link),
        "color" => ui.picker.set(true),
        h if h.starts_with("heading_") => {
            if let Ok(level) = h["heading_".len()..].parse() {
                ed.borrow_mut().heading(level);
            }
        }
        _ => {}
    }
}

#[component]
pub fn App() -> impl IntoView {
    let ui = Ui {
        status: RwSignal::new(Status::default()),
        file_name: RwSignal::new("Untitled".to_owned()),
        message: RwSignal::new(None),
        picker: RwSignal::new(false),
        busy: RwSignal::new(false),
    };
    let surface = NodeRef::<leptos::html::Div>::new();

    Effect::new(move |_| {
        let Some(el) = surface.get() else { return };
        if editor().is_some() {
            return;
        }
        let ed = Editor::attach(el.into());
        // Called while the editor is borrowed: must not touch it.
        let last = Rc::new(RefCell::new(None::<(bool, Option<String>)>));
        ed.borrow_mut().set_status_listener(Rc::new(move |s: Status| {
            let key = (s.dirty, s.path.clone());
            if last.borrow().as_ref() != Some(&key) {
                set_title(ui, key.1.as_deref(), key.0);
                let dirty = key.0;
                *last.borrow_mut() = Some(key);
                spawn_local(async move {
                    #[derive(Serialize)]
                    struct Args {
                        dirty: bool,
                    }
                    let _: Result<(), _> = tauri::invoke("set_dirty", &Args { dirty }).await;
                });
            }
            ui.status.set(s);
        }));
        EDITOR.with(|e| *e.borrow_mut() = Some(ed.clone()));
        ed.borrow().focus();

        tauri::listen("menu", move |payload| {
            if let Some(id) = payload.as_string() {
                on_menu(ui, &id);
            }
        });
        tauri::listen("close-requested", move |_| {
            spawn_local(async move {
                if confirm_discard().await {
                    let _: Result<(), _> = tauri::invoke("close_window", &()).await;
                }
            });
        });
        tauri::listen("open-file", move |payload| {
            if let Some(path) = payload.as_string() {
                spawn_local(async move {
                    if confirm_discard().await {
                        open_path(path).await;
                    }
                });
            }
        });
        spawn_local(async move {
            if let Ok(Some(path)) = tauri::invoke::<_, Option<String>>("take_pending_open", &()).await {
                open_path(path).await;
            }
        });
    });

    let hex = RwSignal::new(String::new());
    let background = RwSignal::new(false);
    let apply_color = move |value: String| {
        match Color::parse(&value) {
            Some(c) => {
                if let Some(ed) = editor() {
                    ed.borrow_mut().color(c, background.get_untracked());
                    ed.borrow().focus();
                }
                ui.picker.set(false);
            }
            None => flash(ui, format!("“{value}” is not a color")),
        }
    };

    view! {
        <div class="app">
            <div class="scroller">
                <div class="editor" node_ref=surface></div>
            </div>
            <Show when=move || ui.picker.get()>
                <div class="picker" on:mousedown=|e| {
                    // Keep the editor's selection while picking.
                    let tag = event_target::<web_sys::Element>(&e).tag_name();
                    if tag != "INPUT" { e.prevent_default(); }
                }>
                    <div class="picker-row">
                        {SWATCHES.iter().map(|(name, value)| {
                            let value = value.to_string();
                            let style = format!("background:{value}");
                            view! {
                                <button class="swatch" title=*name style=style
                                    on:click=move |_| apply_color(value.clone())></button>
                            }
                        }).collect_view()}
                    </div>
                    <div class="picker-row">
                        <label class="picker-bg">
                            <input type="checkbox" prop:checked=move || background.get()
                                on:change=move |e| background.set(event_target_checked(&e))/>
                            " Background"
                        </label>
                        <input class="picker-hex" placeholder="#hex, rgb(), name"
                            prop:value=move || hex.get()
                            on:input=move |e| hex.set(event_target_value(&e))
                            on:keydown=move |e: web_sys::KeyboardEvent| {
                                if e.key() == "Enter" { apply_color(hex.get_untracked()); }
                                if e.key() == "Escape" { ui.picker.set(false); }
                            }/>
                        <button class="picker-close" on:click=move |_| {
                            ui.picker.set(false);
                            if let Some(ed) = editor() { ed.borrow().focus(); }
                        }>"Close"</button>
                    </div>
                </div>
            </Show>
            <footer class="status">
                <span class="status-file">
                    {move || ui.file_name.get()}
                    {move || if ui.status.get().dirty { " • edited" } else { "" }}
                </span>
                <span class="status-msg">
                    {move || if ui.busy.get() { Some("Exporting PDF…".to_owned()) } else { ui.message.get() }}
                </span>
                <span class="status-count">
                    {move || {
                        let s = ui.status.get();
                        format!("{} words · {} characters", s.words, s.chars)
                    }}
                </span>
            </footer>
        </div>
    }
}

/// Hooks for end-to-end tests (see `e2e/`).
pub mod testing {
    use super::editor;

    pub fn text() -> String {
        editor().map(|e| e.borrow().text().to_owned()).unwrap_or_default()
    }

    pub fn load(text: &str) {
        if let Some(e) = editor() {
            e.borrow_mut().load(text, None);
            e.borrow().focus();
        }
    }

    pub fn selection() -> Vec<u32> {
        editor().map(|e| e.borrow().selection_range()).map_or_else(Vec::new, |(a, h)| vec![a as u32, h as u32])
    }

    pub fn select(anchor: u32, head: u32) {
        if let Some(e) = editor() {
            e.borrow_mut().select(anchor as usize, head as usize);
        }
    }
}
