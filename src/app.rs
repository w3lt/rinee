//! The application shell: file commands, menu handling, status bar and the
//! color picker around the editor.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use leptos::prelude::*;
use leptos::task::spawn_local;

use rinee_core::export::{Request, Target};
use rinee_core::find::FindOptions;
use serde::Serialize;

use wasm_bindgen::JsValue;

use crate::dom;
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
    /// What a long task under way is doing, shown in the status bar.
    busy: RwSignal<Option<&'static str>>,
    find: Find,
    outline_open: RwSignal<bool>,
    sources_open: RwSignal<bool>,
    /// The source being edited in the Sources pane (`Some(None)` for a new
    /// one), and its declaration as edited so far.
    source_editing: RwSignal<Option<Option<String>>>,
    source_text: RwSignal<String>,
    files_open: RwSignal<bool>,
    /// What the Files panel shows.
    files: RwSignal<FileTree>,
    /// Changed to have the Files panel read its folders again.
    files_stale: RwSignal<u32>,
    /// Quick Open, while it is shown.
    quick: RwSignal<Option<QuickOpen>>,
    /// File › Rename…, while it is shown.
    rename: RwSignal<Option<Rename>>,
    /// Find in Folder, while it is shown.
    search: RwSignal<Option<FolderSearch>>,
}

/// Today's local date, as YYYY-MM-DD.
fn today() -> String {
    let d = js_sys::Date::new_0();
    format!("{:04}-{:02}-{:02}", d.get_full_year(), d.get_month() + 1, d.get_date())
}

/// The documentation, which Help › Documentation opens in the browser.
const DOCS_URL: &str = "https://w3lt.github.io/rinee/docs/";

/// Where the spell checking setting is remembered.
const SPELL_KEY: &str = "rinee.spellcheck";
/// Where the bracket pairing setting is remembered.
const PAIR_KEY: &str = "rinee.pairBrackets";
/// Where the auto save setting is remembered; unlike the others, it is
/// off until turned on.
const AUTOSAVE_KEY: &str = "rinee.autoSave";

/// Whether a remembered setting is on: on unless turned off, except auto
/// save, which is off unless turned on.
fn setting_on(key: &str) -> bool {
    let stored = local_storage().and_then(|s| s.get_item(key).ok().flatten());
    match stored.as_deref() {
        Some(v) => v != "0",
        None => key != AUTOSAVE_KEY,
    }
}

thread_local! {
    /// Set when an automatic save failed, so it does not ask again after
    /// every pause; a save by hand clears it.
    static AUTOSAVE_PAUSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Saves a document that has a file, when auto save is on.
async fn auto_save() {
    let has_file = editor().is_some_and(|e| e.borrow().is_dirty() && e.borrow().path().is_some());
    if has_file && setting_on(AUTOSAVE_KEY) && !AUTOSAVE_PAUSED.get() && !save(false).await {
        AUTOSAVE_PAUSED.set(true);
    }
}

/// Where View › Appearance is remembered: the chosen item's id.
const THEME_KEY: &str = "rinee.theme";
const THEMES: [&str; 3] = ["theme_system", "theme_light", "theme_dark"];

fn saved_theme() -> &'static str {
    let stored = local_storage().and_then(|s| s.get_item(THEME_KEY).ok().flatten());
    THEMES.into_iter().find(|t| stored.as_deref() == Some(*t)).unwrap_or(THEMES[0])
}

/// Gives this window the look of View › Appearance item `id`, and checks
/// that item.
fn apply_theme(id: &'static str) {
    let name = id.strip_prefix("theme_").filter(|n| *n != "system");
    if let Some(root) = web_sys::window().and_then(|w| w.document()).and_then(|d| d.document_element()) {
        let _ = match name {
            Some(n) => root.set_attribute("data-theme", n),
            None => root.remove_attribute("data-theme"),
        };
    }
    for t in THEMES {
        show_setting(t, t == id);
    }
    #[derive(Serialize)]
    struct Args {
        theme: Option<&'static str>,
    }
    spawn_local(async move {
        let _: Result<(), String> = tauri::invoke("set_theme", &Args { theme: name }).await;
    });
}

/// Shows the setting toggled by menu item `id` as on or off there.
fn show_setting(id: &'static str, on: bool) {
    #[derive(Serialize)]
    struct Args {
        id: &'static str,
        checked: bool,
    }
    spawn_local(async move {
        let _: Result<(), String> = tauri::invoke("set_menu_checked", &Args { id, checked: on }).await;
    });
}

/// Makes this window follow a setting, given by its menu item `id`.
fn apply_setting(id: &str, on: bool) {
    let Some(ed) = editor() else { return };
    match id {
        "toggle_spellcheck" => ed.borrow().set_spellcheck(on),
        "toggle_pair_brackets" => ed.borrow_mut().set_pair_brackets(on),
        "toggle_auto_save" => AUTOSAVE_PAUSED.set(false),
        // Chosen in another window.
        t if on && let Some(&theme) = THEMES.iter().find(|&&x| x == t) => apply_theme(theme),
        _ => {}
    }
}

/// Turns a remembered setting over; returns whether it is now on.
fn toggle_setting(key: &str) -> bool {
    let on = !setting_on(key);
    if let Some(store) = local_storage() {
        let _ = store.set_item(key, if on { "1" } else { "0" });
    }
    on
}

/// Where the zoom level is remembered.
const ZOOM_KEY: &str = "rinee.zoom";
const ZOOM_STEPS: [f64; 9] = [0.7, 0.8, 0.9, 1.0, 1.1, 1.25, 1.4, 1.6, 1.8];

/// Zooms the document text in (`1`), out (`-1`) or back to its actual
/// size (`0`), and remembers the level.
fn zoom(step: i32) {
    let current = saved_zoom();
    let i = ZOOM_STEPS.iter().position(|z| (z - current).abs() < 1e-6).unwrap_or(3);
    let next = match step {
        0 => 1.0,
        s => ZOOM_STEPS[(i as i32 + s).clamp(0, ZOOM_STEPS.len() as i32 - 1) as usize],
    };
    if let Some(store) = local_storage() {
        let _ = store.set_item(ZOOM_KEY, &next.to_string());
    }
    apply_zoom(next);
}

fn saved_zoom() -> f64 {
    local_storage()
        .and_then(|s| s.get_item(ZOOM_KEY).ok().flatten())
        .and_then(|z| z.parse().ok())
        .filter(|z| ZOOM_STEPS.contains(z))
        .unwrap_or(1.0)
}

fn apply_zoom(z: f64) {
    if let Some(root) = web_sys::window().and_then(|w| w.document()).and_then(|d| d.document_element()) {
        let _ = wasm_bindgen::JsCast::unchecked_into::<web_sys::HtmlElement>(root)
            .style()
            .set_property("--zoom", &z.to_string());
    }
}

/// Where the outline sidebar's visibility is remembered.
const OUTLINE_KEY: &str = "rinee.outline";
const FILES_KEY: &str = "rinee.files";
/// Where the Sources pane's visibility is remembered.
const SOURCES_KEY: &str = "rinee.sources";
/// Where the sidebars' widths, as last dragged, are remembered.
const FILES_WIDTH_KEY: &str = "rinee.files.width";
const OUTLINE_WIDTH_KEY: &str = "rinee.outline.width";
const SOURCES_WIDTH_KEY: &str = "rinee.sources.width";
/// A sidebar's width at first, and how narrow or wide it can be dragged.
const SIDEBAR_WIDTH: f64 = 240.0;
const SIDEBAR_MIN: f64 = 160.0;
const SIDEBAR_MAX: f64 = 480.0;
/// Dragged narrower than this, a sidebar is hidden instead.
const SIDEBAR_COLLAPSE: f64 = 80.0;
/// The Sources pane's width at first.
const SOURCES_WIDTH: f64 = 280.0;

/// Whether the sidebar whose width is remembered under `key` is the
/// Sources pane, at the right: dragged left, it widens.
fn at_right(key: &str) -> bool {
    key == SOURCES_WIDTH_KEY
}

/// The usual width of the sidebar remembered under `key`.
fn usual_width(key: &str) -> f64 {
    if at_right(key) { SOURCES_WIDTH } else { SIDEBAR_WIDTH }
}

/// `w` made a width the sidebar remembered under `key` can have: the
/// Sources pane is never more than half the window (as its style keeps
/// it while the window is resized), the others than `SIDEBAR_MAX`.
fn fit_width(key: &str, w: f64) -> f64 {
    let widest = if at_right(key) {
        let window = web_sys::window().and_then(|w| w.inner_width().ok()).and_then(|w| w.as_f64());
        window.map_or(SIDEBAR_MAX, |w| (w / 2.0).floor())
    } else {
        SIDEBAR_MAX
    };
    w.max(SIDEBAR_MIN).min(widest).round()
}

/// A sidebar's width as last dragged, or the usual one.
fn saved_width(key: &str) -> f64 {
    let saved = local_storage().and_then(|s| s.get_item(key).ok().flatten()).and_then(|w| w.parse::<f64>().ok());
    fit_width(key, saved.filter(|w| w.is_finite()).unwrap_or_else(|| usual_width(key)))
}

/// Sets a sidebar's width and remembers it.
fn set_width(width: RwSignal<f64>, key: &str, w: f64) {
    let w = fit_width(key, w);
    width.set(w);
    if let Some(store) = local_storage() {
        let _ = store.set_item(key, &w.to_string());
    }
}

fn local_storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

/// The find bar's state.
#[derive(Clone, Copy)]
struct Find {
    open: RwSignal<bool>,
    query: RwSignal<String>,
    replacement: RwSignal<String>,
    case_sensitive: RwSignal<bool>,
    whole_word: RwSignal<bool>,
    regex: RwSignal<bool>,
    query_input: NodeRef<leptos::html::Input>,
    replace_input: NodeRef<leptos::html::Input>,
}

impl Find {
    fn options(self) -> FindOptions {
        FindOptions {
            case_sensitive: self.case_sensitive.get_untracked(),
            whole_word: self.whole_word.get_untracked(),
            regex: self.regex.get_untracked(),
        }
    }

    /// Runs the search for the current query.
    fn run(self) {
        if let Some(ed) = editor() {
            ed.borrow_mut().find(&self.query.get_untracked(), self.options());
        }
    }

    /// Opens the bar (seeded with the selected text) and focuses a field.
    fn show(self, replace: bool) {
        // Once open, the selection is usually a match: keep the query (a
        // pattern, maybe) rather than replace it with what it matched.
        if !self.open.get_untracked()
            && let Some(ed) = editor()
        {
            let selected = ed.borrow_mut().selected_text();
            if !selected.is_empty() && !selected.contains('\n') {
                self.query.set(selected);
            }
        }
        self.open.set(true);
        self.run();
        request_animation_frame(move || {
            let input = if replace { self.replace_input.get_untracked() } else { self.query_input.get_untracked() };
            if let Some(input) = input {
                let _ = input.focus();
                input.select();
            }
        });
    }

    fn step(self, backwards: bool) {
        if !self.open.get_untracked() || self.query.get_untracked().is_empty() {
            return self.show(false);
        }
        if let Some(ed) = editor() {
            ed.borrow_mut().find_step(backwards);
        }
    }

    fn close(self) {
        if self.open.get_untracked() {
            self.open.set(false);
            if let Some(ed) = editor() {
                ed.borrow_mut().close_find();
            }
        }
    }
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

#[derive(serde::Deserialize)]
struct Opened {
    path: String,
    text: String,
    modified: Option<u64>,
}

thread_local! {
    /// When the open file was last modified on disk, as of our last read or
    /// write; a different time means another program changed it.
    static DISK_MODIFIED: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
    /// The outside change the user was last told about.
    static WARNED_MODIFIED: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// What a save gets when the file changed on disk since it was read.
const CHANGED_ON_DISK: &str = "rinee:changed-on-disk";

async fn read_file(path: String) -> Result<Opened, String> {
    #[derive(Serialize)]
    struct Args {
        path: String,
    }
    tauri::invoke("read_file", &Args { path }).await
}

async fn open_path(path: String) {
    match read_file(path).await {
        Ok(f) => {
            if let Some(ed) = editor() {
                DISK_MODIFIED.set(f.modified);
                remember(&f.path).await;
                ed.borrow_mut().load(&f.text, Some(f.path));
                ed.borrow().focus();
            }
        }
        Err(e) => tauri::show_error("Cannot open file", &e).await,
    }
}

/// A folder's folders and documents, as the Files panel lists them.
#[derive(serde::Deserialize, Default, Clone)]
struct Folder {
    folders: Vec<String>,
    documents: Vec<String>,
}

/// What the Files panel shows: the open document's folder (`root`), the
/// folders read so far, and those opened in it.
#[derive(Clone, Default)]
struct FileTree {
    root: Option<String>,
    current: Option<String>,
    folders: HashMap<String, Folder>,
    open: HashSet<String>,
}

/// Opens or closes folder `dir` in the Files panel, reading it to open it.
fn toggle_folder(files: RwSignal<FileTree>, dir: String) {
    if files.with_untracked(|t| t.open.contains(&dir)) {
        files.update(|t| {
            t.open.remove(&dir);
        });
        focus_folder(&dir);
        return;
    }
    spawn_local(async move {
        let folder = list_folder(&dir).await;
        focus_folder(&dir);
        files.update(|t| {
            t.folders.insert(dir.clone(), folder);
            t.open.insert(dir);
        });
    });
}

/// Scrolls the Files panel to the document open, if it is out of sight.
fn reveal_current_file() {
    reveal_current("nav.files");
}

/// Scrolls the sidebar `nav` to its current entry, if it is out of sight.
fn reveal_current(nav: &str) {
    let Some(nav) = document().query_selector(nav).ok().flatten() else { return };
    let Some(el) = nav.query_selector(".outline-item.current").ok().flatten() else { return };
    let (box_, at) = (nav.get_bounding_client_rect(), el.get_bounding_client_rect());
    if at.top() < box_.top() {
        el.scroll_into_view_with_bool(true);
    } else if at.bottom() > box_.bottom() {
        el.scroll_into_view_with_bool(false);
    }
}

/// Scrolls the completion list just enough to show its suggestion `i`.
fn reveal_suggestion(i: usize) {
    use wasm_bindgen::JsCast;
    let Some(list) = document().get_element_by_id("completion-list") else { return };
    let Some(item) = document().get_element_by_id(&format!("completion-item-{i}")) else { return };
    let Ok(item) = item.dyn_into::<web_sys::HtmlElement>() else { return };
    // The list is fixed, so the item's offsets are within it.
    let (top, bottom) = (item.offset_top(), item.offset_top() + item.offset_height());
    if top < list.scroll_top() {
        list.set_scroll_top(top);
    } else if bottom > list.scroll_top() + list.client_height() {
        list.set_scroll_top(bottom - list.client_height());
    }
}

/// Shows the document's own right-click menu (the clipboard's items and
/// Add Source…) in place of the browser's.
fn editor_menu(ev: web_sys::MouseEvent) {
    if !tauri::available() {
        return;
    }
    ev.prevent_default();
    spawn_local(async {
        let _: Result<(), String> = tauri::invoke("editor_menu", &()).await;
    });
}

/// Shows the menu for the document (or folder) at `path` that the Files
/// panel was right-clicked on: Open in New Window, Show in Finder.
fn file_menu(ev: &web_sys::MouseEvent, path: String, document: bool) {
    ev.prevent_default();
    #[derive(Serialize)]
    struct Args {
        path: String,
        document: bool,
    }
    spawn_local(async move {
        let _: Result<(), String> = tauri::invoke("file_menu", &Args { path, document }).await;
    });
}

/// Puts the keyboard on folder `dir`'s entry once the panel is drawn
/// again, so the arrows go on from there: the click that opened it gave
/// it none (WebKit's buttons take no focus from the mouse), and drawing
/// the entries again took it from the key that did.
fn focus_folder(dir: &str) {
    let selector = format!(".files .folder[title=\"{}\"]", dir.replace('\\', "\\\\").replace('"', "\\\""));
    request_animation_frame(move || {
        if let Some(el) = document().query_selector(&selector).ok().flatten() {
            let _ = wasm_bindgen::JsCast::unchecked_into::<web_sys::HtmlElement>(el).focus();
        }
    });
}

/// The entries of folder `dir` in the Files panel, nested `depth` deep:
/// its folders (with those opened, their entries) and its documents.
fn folder_view(tree: &FileTree, dir: &str, depth: usize, files: RwSignal<FileTree>) -> AnyView {
    let Some(folder) = tree.folders.get(dir) else { return ().into_any() };
    let indent = format!("padding-left:{}px", 10 + 14 * depth);
    if depth > 0 && folder.folders.is_empty() && folder.documents.is_empty() {
        return view! { <p class="outline-empty" style=indent>"No documents"</p> }.into_any();
    }
    let folders = folder
        .folders
        .iter()
        .map(|sub| {
            let open = tree.open.contains(sub);
            let target = sub.clone();
            view! {
                <button class="outline-item folder" style=indent.clone() title=sub.clone()
                    aria-expanded=open.to_string() tabindex="-1" on:click=move |_| toggle_folder(files, target.clone())
                    on:contextmenu={let path = sub.clone(); move |ev| file_menu(&ev, path.clone(), false)}>
                    // aria-expanded says it; the arrow isn't read out.
                    <span aria-hidden="true">{if open { "▾ " } else { "▸ " }}</span>
                    {file_name(Some(sub))}
                </button>
                {open.then(|| folder_view(tree, sub, depth + 1, files))}
            }
        })
        .collect_view();
    let documents = folder
        .documents
        .iter()
        .map(|path| {
            let here = tree.current.as_deref() == Some(path.as_str());
            let target = path.clone();
            view! {
                <button class="outline-item" class:current=here style=indent.clone() title=path.clone()
                    aria-current=here.then_some("page")
                    // The panel's one stop for Tab, the arrows going on from
                    // there: WebKit's Tab passes over buttons, but not one
                    // given a tabindex.
                    tabindex=if here { "0" } else { "-1" }
                    on:contextmenu={let path = path.clone(); move |ev| file_menu(&ev, path.clone(), true)}
                    on:click=move |_| if !here { spawn_local(switch_to(target.clone())) }>
                    {file_name(Some(path))}
                </button>
            }
        })
        .collect_view();
    view! { {folders}{documents} }.into_any()
}

/// A sidebar (Files or Outline) from the keyboard: the up and down arrows,
/// Home and End move between its entries; in Files, the right arrow opens
/// a folder, the left one closes it.
fn sidebar_key(ev: &web_sys::KeyboardEvent) {
    use wasm_bindgen::JsCast;
    let Some(nav) = ev.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) else { return };
    let Some(at) = ev.target().and_then(|t| t.dyn_into::<web_sys::HtmlElement>().ok()) else { return };
    let Ok(list) = nav.query_selector_all(".outline-item, .files-new") else { return };
    let items: Vec<web_sys::HtmlElement> =
        (0..list.length()).filter_map(|i| list.item(i)?.dyn_into::<web_sys::HtmlElement>().ok()).collect();
    let Some(i) = items.iter().position(|el| *el == at) else { return };
    // From here on the entry at hand is marked, as WebKit marks only one
    // reached with Tab, until the mouse is pressed in the panel.
    let _ = nav.class_list().add_1("keys");
    let expanded = at.get_attribute("aria-expanded");
    let to = match ev.key().as_str() {
        "ArrowDown" => i + 1,
        "ArrowUp" => i.wrapping_sub(1),
        "Home" => 0,
        "End" => items.len() - 1,
        "ArrowRight" | "ArrowLeft" => {
            ev.prevent_default();
            let open = ev.key() == "ArrowRight";
            if expanded.as_deref() == Some(if open { "false" } else { "true" }) {
                at.click();
            }
            return;
        }
        _ => return,
    };
    ev.prevent_default();
    if let Some(el) = items.get(to) {
        let _ = el.focus();
    }
}

/// A press in a sidebar: its entries are no longer marked as at the keys'.
fn sidebar_mouse(ev: web_sys::MouseEvent) {
    if let Some(nav) = ev.current_target().and_then(|t| wasm_bindgen::JsCast::dyn_into::<web_sys::Element>(t).ok()) {
        let _ = nav.class_list().remove_1("keys");
    }
}

/// Opens a new, empty document made in `dir`, ready to be named.
async fn new_document_in(ui: Ui, dir: String) {
    // Asked first, so no document is made for nothing.
    if !confirm_discard().await {
        return;
    }
    #[derive(Serialize)]
    struct Args<'a> {
        dir: &'a str,
    }
    match tauri::invoke::<_, String>("create_document", &Args { dir: &dir }).await {
        Ok(path) => {
            open_path(path.clone()).await;
            if editor().is_some_and(|ed| ed.borrow().path() == Some(path.as_str())) {
                show_rename(ui);
            }
        }
        Err(e) => tauri::show_error("Cannot create a document", &e).await,
    }
}

async fn list_folder(dir: &str) -> Folder {
    #[derive(Serialize)]
    struct Args<'a> {
        dir: &'a str,
    }
    tauri::invoke("list_folder", &Args { dir }).await.unwrap_or_default()
}

/// The folder holding the file at `path`.
fn parent_folder(path: &str) -> String {
    match path.rsplit_once(['/', '\\']) {
        Some(("", _)) => "/".to_owned(),
        Some((dir, _)) => dir.to_owned(),
        None => ".".to_owned(),
    }
}

/// Keeps macOS from correcting what is typed into a field: searches,
/// replacements, file and color names are not prose. WebKit's own
/// attribute, which Leptos has no name for.
fn no_autocorrect(el: web_sys::Element) {
    let _ = el.set_attribute("autocorrect", "off");
}

/// Quick Open: the documents under a folder, and the letters typed to
/// pick one.
#[derive(Clone, Default)]
struct QuickOpen {
    root: String,
    paths: Vec<String>,
    query: String,
    /// Which of the matches shown is picked.
    pick: usize,
}

impl QuickOpen {
    /// The documents the query matches, best first, as many as are shown.
    fn matches(&self) -> Vec<String> {
        let ranked = rinee_core::quick_open::rank(&self.query, &self.paths, &self.root);
        ranked.into_iter().take(12).map(|i| self.paths[i].clone()).collect()
    }
}

/// Shows Quick Open for the documents under the Files panel's folder, or
/// else this document's.
async fn show_quick_open(ui: Ui) {
    let Some(path) = editor().and_then(|ed| ed.borrow().path().map(str::to_owned)) else {
        return flash(ui, "Save the document to open others beside it".to_owned());
    };
    let root = ui.files.with_untracked(|t| t.root.clone()).unwrap_or_else(|| parent_folder(&path));
    #[derive(Serialize)]
    struct Args<'a> {
        dir: &'a str,
    }
    let paths = tauri::invoke("documents_under", &Args { dir: &root }).await.unwrap_or_default();
    ui.quick.set(Some(QuickOpen { root, paths, ..QuickOpen::default() }));
}

/// File › Rename…: the name being typed, and why the last one was refused.
#[derive(Clone, Default)]
struct Rename {
    name: String,
    error: Option<String>,
    /// Another document being renamed, one no window shows (from the Files
    /// panel); this window's own when `None`.
    other: Option<String>,
}

/// Shows File › Rename… for this document, or Save As for one not saved.
fn show_rename(ui: Ui) {
    let Some(path) = editor().and_then(|ed| ed.borrow().path().map(str::to_owned)) else {
        return on_menu(ui, "save_as");
    };
    ui.rename.set(Some(Rename { name: file_name(Some(&path)), error: None, other: None }));
}

/// Shows Rename… for the document at `path`, chosen in the Files panel,
/// which no window shows unless this one.
fn show_rename_of(ui: Ui, path: &str) {
    if editor().is_some_and(|ed| ed.borrow().path() == Some(path)) {
        return show_rename(ui);
    }
    ui.rename.set(Some(Rename { name: file_name(Some(path)), error: None, other: Some(path.to_owned()) }));
}

/// Closes File › Rename…, renaming the document to the name typed if
/// `apply`; stays open to show why when it can't.
fn close_rename(ui: Ui, apply: bool) {
    let name = ui.rename.with_untracked(|r| r.as_ref().map(|r| r.name.clone())).unwrap_or_default();
    let other = ui.rename.with_untracked(|r| r.as_ref().and_then(|r| r.other.clone()));
    let path = other.clone().or_else(|| editor().and_then(|ed| ed.borrow().path().map(str::to_owned)));
    let (Some(path), true) = (path, apply) else {
        ui.rename.set(None);
        if let Some(ed) = editor() {
            ed.borrow().focus();
        }
        return;
    };
    spawn_local(async move {
        #[derive(Serialize)]
        struct Args<'a> {
            path: &'a str,
            name: &'a str,
        }
        let command = if other.is_some() { "rename_file" } else { "rename_document" };
        match tauri::invoke::<_, String>(command, &Args { path: &path, name: &name }).await {
            Ok(to) => {
                ui.rename.set(None);
                ui.files_stale.update(|n| *n += 1);
                if let Some(ed) = editor() {
                    if other.is_none() {
                        ed.borrow_mut().renamed(to);
                    }
                    ed.borrow().focus();
                }
            }
            Err(e) => ui.rename.update(|r| {
                if let Some(r) = r {
                    r.error = Some(e);
                }
            }),
        }
    });
}

/// Find in Folder: text looked for in the documents under a folder, and
/// the lines found.
#[derive(Clone, Default)]
struct FolderSearch {
    root: String,
    query: String,
    hits: Vec<Hit>,
    /// The query `hits` are for, once searched.
    searched: Option<String>,
    pick: usize,
}

/// A line found by Find in Folder.
#[derive(serde::Deserialize, Clone, Debug, PartialEq)]
struct Hit {
    path: String,
    line: usize,
    text: String,
}

/// Shows Find in Folder for the Files panel's folder, or else this
/// document's, holding the selected text if any.
fn show_folder_search(ui: Ui) {
    if ui.search.with_untracked(Option::is_some) {
        // Already shown: back to its field.
        if let Some(input) = document().query_selector(".search-input").ok().flatten() {
            let input: web_sys::HtmlInputElement = wasm_bindgen::JsCast::unchecked_into(input);
            let _ = input.focus();
            input.select();
        }
        return;
    }
    let Some(ed) = editor() else { return };
    let Some(path) = ed.borrow().path().map(str::to_owned) else {
        return flash(ui, "Save the document to search those beside it".to_owned());
    };
    let selected = ed.borrow_mut().selected_text();
    let query = if selected.contains('\n') { String::new() } else { selected };
    // The last search's folder while this document is in it (opened from
    // there, say), else the Files panel's, else this document's.
    let within = |root: &str| path.strip_prefix(root).is_some_and(|rest| rest.starts_with(['/', '\\']));
    let last = LAST_SEARCH.take().filter(|s| within(&s.root));
    let root = ui.files.with_untracked(|t| t.root.clone()).filter(|r| within(r));
    let root = root.or_else(|| last.as_ref().map(|s| s.root.clone())).unwrap_or_else(|| parent_folder(&path));
    // With nothing selected, the last search comes back, read again.
    let last = last.filter(|s| s.root == root && query.is_empty());
    ui.search.set(Some(last.unwrap_or(FolderSearch { root, query, ..FolderSearch::default() })));
    search_folder_soon(ui);
}

/// Searches for the query once typing pauses, keeping the results only
/// if the query is still the same by then.
fn search_folder_soon(ui: Ui) {
    let Some((root, query)) = ui.search.with_untracked(|s| s.as_ref().map(|s| (s.root.clone(), s.query.clone())))
    else {
        return;
    };
    let current = move |q: &str| ui.search.with_untracked(|s| s.as_ref().is_some_and(|s| s.query == q));
    set_timeout(
        move || {
            if !current(&query) {
                return;
            }
            spawn_local(async move {
                #[derive(Serialize)]
                struct Args<'a> {
                    dir: &'a str,
                    query: &'a str,
                }
                let hits: Vec<Hit> = if query.trim().is_empty() {
                    Vec::new()
                } else {
                    tauri::invoke("search_folder", &Args { dir: &root, query: &query }).await.unwrap_or_default()
                };
                if current(&query) {
                    ui.search.update(|s| {
                        if let Some(s) = s {
                            s.hits = hits;
                            s.searched = Some(query);
                            s.pick = 0;
                        }
                    });
                }
            });
        },
        std::time::Duration::from_millis(200),
    );
}

/// Closes Find in Folder, opening the document of `hit` at the line found
/// if given.
fn close_folder_search(ui: Ui, hit: Option<Hit>) {
    let query = ui.search.with_untracked(|s| s.as_ref().map(|s| s.query.trim().to_owned()).unwrap_or_default());
    // Kept for showing again, closed.
    let kept = ui.search.get_untracked();
    ui.search.set(None);
    LAST_SEARCH.set(kept);
    let Some(hit) = hit else {
        if let Some(ed) = editor() {
            ed.borrow().focus();
        }
        return;
    };
    spawn_local(async move {
        let here = |p: &str| editor().is_some_and(|ed| ed.borrow().path() == Some(p));
        if !here(&hit.path) {
            switch_to(hit.path.clone()).await;
        }
        // Not when the document is in another window, or was not opened.
        if !here(&hit.path) {
            return;
        }
        let Some(ed) = editor() else { return };
        let found = {
            let ed = ed.borrow();
            let text = ed.text();
            let line_start: usize = text.split_inclusive('\n').take(hit.line.saturating_sub(1)).map(str::len).sum();
            let matches = rinee_core::find::find_all(&text, &query, FindOptions::default());
            matches.into_iter().find(|m| m.start >= line_start)
        };
        if let Some(m) = found {
            let mut ed = ed.borrow_mut();
            ed.go_to(m.start);
            ed.select(m.start, m.end);
        }
    });
}

thread_local! {
    /// Find in Folder as last closed, shown again by the next one.
    static LAST_SEARCH: std::cell::RefCell<Option<FolderSearch>> = const { std::cell::RefCell::new(None) };
}

/// Closes Quick Open, opening `path` if given.
fn close_quick_open(ui: Ui, path: Option<String>) {
    ui.quick.set(None);
    match path {
        Some(p) => spawn_local(switch_to(p)),
        None => {
            if let Some(ed) = editor() {
                ed.borrow().focus();
            }
        }
    }
}

/// Opens a document from the Files panel in this window, after resolving
/// unsaved changes, unless another window shows it already.
async fn switch_to(path: String) {
    #[derive(Serialize)]
    struct Args<'a> {
        path: &'a str,
    }
    if tauri::invoke::<_, bool>("show_document", &Args { path: &path }).await == Ok(true) {
        return;
    }
    if confirm_discard().await {
        open_path(path).await;
    }
}

/// Opens a file chosen with File › Open or Open Recent, or sent by the
/// system: brings forward the window already showing it, if any, or opens
/// it in this window if it holds only a blank, untitled document, else in a
/// new one.
async fn open_here_or_new_window(path: String) {
    #[derive(Serialize)]
    struct Args {
        path: String,
    }
    if tauri::invoke::<_, bool>("show_document", &Args { path: path.clone() }).await == Ok(true) {
        return;
    }
    let blank = editor().is_none_or(|ed| {
        let ed = ed.borrow();
        ed.path().is_none() && ed.text().trim().is_empty()
    });
    if blank {
        open_path(path).await;
        return;
    }
    if let Err(e) = tauri::invoke::<_, ()>("open_in_new_window", &Args { path }).await {
        tauri::show_error("Cannot open a new window", &e).await;
    }
}

/// Drops the unsaved changes, after asking, for the version on disk.
async fn revert(ui: Ui) {
    let Some(ed) = editor() else { return };
    let (path, dirty) = {
        let ed = ed.borrow();
        (ed.path().map(str::to_owned), ed.is_dirty())
    };
    let Some(path) = path else {
        return flash(ui, "This document has no saved version to go back to".to_owned());
    };
    if !dirty {
        return flash(ui, "No unsaved changes".to_owned());
    }
    let message = format!("Discard your changes to {} and go back to the saved version?", file_name(Some(&path)));
    if tauri::ask("Revert to Saved", &message, "Revert", "Cancel").await {
        open_path(path).await;
    } else {
        ed.borrow().focus();
    }
}

/// Shows the document's file in the file manager.
async fn show_in_folder(ui: Ui) {
    let Some(path) = editor().and_then(|ed| ed.borrow().path().map(str::to_owned)) else {
        return flash(ui, "This document has no file yet: save it first".to_owned());
    };
    #[derive(Serialize)]
    struct Args {
        path: String,
    }
    if let Err(e) = tauri::invoke::<_, ()>("show_in_folder", &Args { path }).await {
        tauri::show_error("Cannot show the file", &e).await;
    }
}

/// Saves; asks for a path when there is none or `save_as`. True on success.
async fn save(save_as: bool) -> bool {
    let Some(ed) = editor() else { return false };
    let (text, current) = {
        let ed = ed.borrow();
        (ed.text(), ed.path().map(str::to_owned))
    };
    let path = match current.clone().filter(|_| !save_as) {
        Some(p) => p,
        None => {
            // Save As offers the file's own name; a new document gets one
            // from its title.
            let default = current.unwrap_or_else(|| current_default_name(".rin"));
            match tauri::pick_save(tauri::RIN, Some(default), "Save Document").await {
                Some(p) => p,
                None => return false,
            }
        }
    };
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Args<'a> {
        path: &'a str,
        text: &'a str,
        expected_modified: Option<u64>,
    }
    // Saving over the file we read: make sure nobody changed it meanwhile.
    let same_file = ed.borrow().path() == Some(path.as_str());
    let mut expected_modified = DISK_MODIFIED.get().filter(|_| same_file);
    loop {
        let args = Args { path: &path, text: &text, expected_modified };
        match tauri::invoke::<_, Option<u64>>("write_file", &args).await {
            Ok(modified) => {
                DISK_MODIFIED.set(modified);
                remember(&path).await;
                ed.borrow_mut().mark_saved(text, path);
                return true;
            }
            Err(e) if e == CHANGED_ON_DISK => {
                let message = format!(
                    "{} was changed by another program since you opened it. Replace it with your version?",
                    file_name(Some(&path))
                );
                if !tauri::ask("File changed on disk", &message, "Replace", "Cancel").await {
                    return false;
                }
                expected_modified = None;
            }
            Err(e) => {
                tauri::show_error("Cannot save", &e).await;
                return false;
            }
        }
    }
}

/// Lists a document under File > Open Recent.
async fn remember(path: &str) {
    #[derive(Serialize)]
    struct Args<'a> {
        path: &'a str,
    }
    let _ = tauri::invoke::<_, ()>("add_recent", &Args { path }).await;
}

/// When the window comes back to the front: a document changed on disk
/// is reloaded if it has no unsaved changes, and flagged otherwise.
async fn check_disk(ui: Ui) {
    let Some(ed) = editor() else { return };
    let Some(path) = ed.borrow().path().map(str::to_owned) else { return };
    #[derive(Serialize)]
    struct Args<'a> {
        path: &'a str,
    }
    let Ok(Some(modified)) = tauri::invoke::<_, Option<u64>>("file_modified", &Args { path: &path }).await else {
        return;
    };
    if DISK_MODIFIED.get() == Some(modified) {
        return;
    }
    if ed.borrow().is_dirty() {
        // Saving will ask; say so once per change.
        if WARNED_MODIFIED.replace(Some(modified)) != Some(modified) {
            flash(ui, format!("{} changed on disk; saving will ask before replacing it", file_name(Some(&path))));
        }
        return;
    }
    if let Ok(f) = read_file(path).await {
        let mut ed = ed.borrow_mut();
        let (anchor, head) = ed.selection_range();
        DISK_MODIFIED.set(f.modified);
        ed.load(&f.text, Some(f.path));
        ed.select(anchor.min(f.text.len()), head.min(f.text.len()));
        drop(ed);
        flash(ui, "Reloaded: the file changed on disk".to_owned());
    }
}

/// A default file name next to the document, with `ext`; for one not
/// saved yet, named after its title or first heading.
fn current_default_name(ext: &str) -> String {
    let Some(ed) = editor() else { return format!("Untitled{ext}") };
    let ed = ed.borrow();
    match ed.path() {
        Some(p) => match p.rfind('.') {
            Some(dot) if dot > p.rfind(['/', '\\']).map_or(0, |s| s + 1) => format!("{}{ext}", &p[..dot]),
            _ => format!("{p}{ext}"),
        },
        None => {
            let name = rinee_core::outline::file_name(ed.state().analysis().document());
            format!("{}{ext}", name.as_deref().unwrap_or("Untitled"))
        }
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
        Choice::Discard => {
            clear_recovery().await;
            true
        }
        Choice::Cancel => false,
    }
}

/// How long typing must pause before the recovery copy is updated.
const RECOVERY_DELAY: std::time::Duration = std::time::Duration::from_secs(2);

async fn clear_recovery() {
    let _: Result<(), _> = tauri::invoke("clear_recovery", &()).await;
}

/// Updates the recovery copy when the document has unsaved changes that
/// differ from the last copy.
async fn save_recovery(last: Rc<RefCell<String>>) {
    let Some(ed) = editor() else { return };
    let (dirty, text, path) = {
        let ed = ed.borrow();
        (ed.is_dirty(), ed.text(), ed.path().map(str::to_owned))
    };
    if !dirty || *last.borrow() == text {
        return;
    }
    #[derive(Serialize)]
    struct Args<'a> {
        path: Option<String>,
        text: &'a str,
    }
    if tauri::invoke::<_, ()>("save_recovery", &Args { path, text: &text }).await.is_ok() {
        *last.borrow_mut() = text;
    }
}

/// Lays the user's `custom.css` over rinee's own look, as Typora's themes:
/// at the start and on each return to the window, so edits show.
async fn load_custom_css() {
    let Ok(css) = tauri::invoke::<_, String>("custom_css", &()).await else { return };
    let Some(doc) = web_sys::window().and_then(|w| w.document()) else { return };
    let current = doc.get_element_by_id("custom-css");
    if css.trim().is_empty() {
        if let Some(style) = current {
            style.remove();
        }
        return;
    }
    if let Some(style) = &current {
        if style.text_content().as_deref() != Some(css.as_str()) {
            style.set_text_content(Some(&css));
        }
        return;
    }
    let Some(head) = doc.head() else { return };
    let Ok(style) = doc.create_element("style") else { return };
    style.set_id("custom-css");
    style.set_text_content(Some(&css));
    // Last, so it wins over rinee's own rules of the same weight.
    let _ = head.append_child(&style);
}

/// Offers to restore the work a previous run left unsaved.
async fn restore_recovery() {
    #[derive(serde::Deserialize)]
    struct Recovery {
        path: Option<String>,
        text: String,
    }
    let Ok(Some(r)) = tauri::invoke::<_, Option<Recovery>>("take_recovery", &()).await else { return };
    let name = file_name(r.path.as_deref());
    let message = format!("rinee closed before changes to {name} were saved. Restore them?");
    if !tauri::ask("Unsaved changes", &message, "Restore", "Discard").await {
        clear_recovery().await;
        // The dialog took the focus; give it back for typing.
        if let Some(ed) = editor() {
            ed.borrow().focus();
        }
        return;
    }
    // On top of the saved version, so they show as unsaved changes.
    let saved = match &r.path {
        Some(p) => match read_file(p.clone()).await {
            Ok(f) => {
                DISK_MODIFIED.set(f.modified);
                f.text
            }
            Err(_) => String::new(),
        },
        None => String::new(),
    };
    let Some(ed) = editor() else { return };
    let mut ed = ed.borrow_mut();
    ed.load(&saved, r.path);
    ed.replace_text(&r.text);
    ed.focus();
}

/// Closes the window once unsaved changes are resolved; false if they
/// are kept.
async fn close_window() -> bool {
    let close = confirm_discard().await;
    if close {
        #[derive(Serialize)]
        struct Args {
            path: Option<String>,
        }
        // Read now: a file just saved as may not have reached the backend.
        let path = editor().and_then(|ed| ed.borrow().path().map(str::to_owned));
        let _: Result<(), _> = tauri::invoke("close_window", &Args { path }).await;
    }
    close
}

/// Closes the window for Quit, which keeping its unsaved changes stops
/// (and a restart to update with it).
async fn quit() {
    if !close_window().await {
        let _: Result<(), _> = tauri::invoke("cancel_quit", &()).await;
    }
}

thread_local! {
    /// The last PDF exported, and from which document: Export PDF Again
    /// writes there without asking.
    static LAST_EXPORT: RefCell<Option<(Option<String>, String)>> = const { RefCell::new(None) };
}

/// What the backend says of an export or a print, tagged with the
/// revision and the resource context it was of.
#[derive(serde::Deserialize)]
struct Exported {
    session: u64,
    revision: u64,
    context: u64,
    warnings: Vec<String>,
}

impl Exported {
    /// Its warnings, if it was of the revision the editor shows now, in
    /// its present resource context: of another, the lines they name may
    /// hold other text.
    fn warnings_for(self, ed: &Editor) -> Vec<String> {
        let version = ed.state().version();
        let now = (version.session.0, version.revision, ed.resources().id());
        if (self.session, self.revision, self.context) == now { self.warnings } else { Vec::new() }
    }
}

/// The request exporting this revision to `target`, or, when the document
/// has errors, `None` once the first is selected and said.
fn export_request(ui: Ui, ed: &Rc<RefCell<Editor>>, target: Target) -> Option<Vec<u8>> {
    let mut ed = ed.borrow_mut();
    match ed.exportable() {
        Ok(state) => {
            let context = ed.resources();
            let request = Request { version: state.version(), context, target, analysis: state.analysis().encode() };
            Some(request.encode())
        }
        Err(first) => {
            flash(ui, format!("Fix the errors first: {first}"));
            None
        }
    }
}

/// Exports to PDF, asking where unless `again` and this document was
/// exported before. A document with errors isn't exported: the first is
/// selected and said.
async fn export_pdf(ui: Ui, again: bool) {
    let Some(ed) = editor() else { return };
    if let Err(first) = ed.borrow_mut().exportable() {
        return flash(ui, format!("Fix the errors first: {first}"));
    }
    let doc_path = ed.borrow().path().map(str::to_owned);
    let previous = LAST_EXPORT.with_borrow(|last| match last {
        Some((doc, out)) if again && *doc == doc_path => Some(out.clone()),
        _ => None,
    });
    let out = match previous {
        Some(out) => out,
        None => match tauri::pick_save(tauri::PDF, Some(current_default_name(".pdf")), "Export PDF").await {
            Some(out) => out,
            None => return,
        },
    };
    let Some(request) = export_request(ui, &ed, Target::File(out.clone())) else { return };
    ui.busy.set(Some("Exporting PDF…"));
    let result: Result<Exported, String> = tauri::invoke_bytes("export_pdf", &request).await;
    ui.busy.set(None);
    match result {
        Ok(exported) => {
            LAST_EXPORT.set(Some((doc_path, out.clone())));
            let warnings = exported.warnings_for(&ed.borrow());
            match warnings.as_slice() {
                [] => flash(ui, format!("Exported {}", file_name(Some(&out)))),
                _ => flash(ui, format!("Exported with {} warning(s): {}", warnings.len(), warnings.join("; "))),
            }
        }
        Err(e) => tauri::show_error("PDF export failed", &e).await,
    }
}

/// Selects the next error or warning and says what it is.
fn next_diagnostic(ui: Ui) {
    let Some(ed) = editor() else { return };
    let message = ed.borrow_mut().next_diagnostic();
    if let Some(message) = message {
        flash(ui, message);
    }
}

/// Prints the document as its PDF export. A document with errors isn't
/// printed: the first is selected and said.
async fn print(ui: Ui) {
    let Some(ed) = editor() else { return };
    let title = file_name(ed.borrow().path());
    let Some(request) = export_request(ui, &ed, Target::Print(title)) else { return };
    ui.busy.set(Some("Preparing to print…"));
    let result: Result<Exported, String> = tauri::invoke_bytes("print_pdf", &request).await;
    ui.busy.set(None);
    match result {
        Ok(exported) => {
            let warnings = exported.warnings_for(&ed.borrow());
            if !warnings.is_empty() {
                flash(ui, format!("Printing with {} warning(s): {}", warnings.len(), warnings.join("; ")));
            }
        }
        Err(e) => tauri::show_error("Cannot print", &e).await,
    }
}

/// An image to add to the document.
enum ImageSource {
    /// Pasted bytes.
    File(web_sys::File),
    /// A dropped file.
    Path(String),
}

/// Stores images beside the document (saving it first if it never was) and
/// links them at the caret.
async fn add_images(ui: Ui, images: Vec<ImageSource>) {
    let Some(ed) = editor() else { return };
    if !tauri::available() {
        return flash(ui, "Images can be added in the rinee app".to_owned());
    }
    if ed.borrow().path().is_none() {
        flash(ui, "Save the document first: images are stored beside it".to_owned());
        if !save(false).await {
            return;
        }
    }
    // The images are stored beside the file and linked relative to it.
    let context = ed.borrow().resources();
    let Some(doc_path) = context.path().map(str::to_owned) else { return };
    let mut paths = Vec::new();
    // The images copied beside the document, to take back if it moves.
    let mut copies = Vec::new();
    for image in images {
        let result = match image {
            ImageSource::File(file) => match dom::data_url(&file).await {
                Ok(data_url) => {
                    #[derive(Serialize)]
                    #[serde(rename_all = "camelCase")]
                    struct Args<'a> {
                        doc_path: &'a str,
                        name: String,
                        data_url: String,
                    }
                    tauri::invoke("save_image", &Args { doc_path: &doc_path, name: file.name(), data_url })
                        .await
                        .map(|p: String| (p, true))
                }
                Err(e) => Err(e),
            },
            ImageSource::Path(path) => {
                #[derive(Serialize)]
                #[serde(rename_all = "camelCase")]
                struct Args<'a> {
                    doc_path: &'a str,
                    path: String,
                }
                #[derive(serde::Deserialize)]
                struct Imported {
                    path: String,
                    copied: bool,
                }
                tauri::invoke("import_image", &Args { doc_path: &doc_path, path })
                    .await
                    .map(|i: Imported| (i.path, i.copied))
            }
        };
        match result {
            Ok((p, copied)) => {
                if copied {
                    copies.push(p.clone());
                }
                paths.push(p);
            }
            Err(e) => flash(ui, e),
        }
    }
    if ed.borrow().resources() != context {
        // Their links would be relative to where the document was: the
        // copies stored there go, so adding them again makes no second one.
        for path in copies {
            #[derive(Serialize)]
            #[serde(rename_all = "camelCase")]
            struct Args<'a> {
                doc_path: &'a str,
                path: String,
            }
            let _: Result<(), String> = tauri::invoke("remove_asset", &Args { doc_path: &doc_path, path }).await;
        }
        return flash(ui, "The document moved while its images were stored: add them again".to_owned());
    }
    ed.borrow_mut().insert_images(&paths);
    if !copies.is_empty() {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Args<'a> {
            doc_path: &'a str,
            paths: Vec<String>,
        }
        let _: Result<(), String> = tauri::invoke("keep_assets", &Args { doc_path: &doc_path, paths: copies }).await;
    }
}

/// Files dropped on the window: images are linked where they land, a
/// Rin document is opened.
fn on_drop(ui: Ui, payload: JsValue) {
    #[derive(serde::Deserialize)]
    struct Position {
        x: f64,
        y: f64,
    }
    #[derive(serde::Deserialize)]
    struct Drop {
        paths: Vec<String>,
        position: Position,
    }
    let Ok(drop) = serde_wasm_bindgen::from_value::<Drop>(payload) else { return };
    spawn_local(async move {
        // Tauri reports physical pixels, but on a Mac the window's own,
        // from the top of its title bar.
        let (scale, top) = if crate::editor::is_mac() {
            (1.0, tauri::title_bar_height().await)
        } else {
            (web_sys::window().map_or(1.0, |w| w.device_pixel_ratio()), 0.0)
        };
        dropped(ui, drop.paths, drop.position.x / scale, drop.position.y / scale - top).await;
    });
}

async fn dropped(ui: Ui, paths: Vec<String>, x: f64, y: f64) {
    if paths.is_empty() {
        // Text, dragged within the editor or from another app.
        #[derive(serde::Deserialize, Default)]
        struct Info {
            text: Option<String>,
            copy: bool,
        }
        let info: Info = tauri::invoke("drop_info", &()).await.unwrap_or_default();
        if let Some(ed) = editor() {
            ed.borrow_mut().drop_text_at(x, y, info.text.as_deref().unwrap_or(""), info.copy);
        }
        return;
    }
    let is_image = |p: &str| {
        let ext = p.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        tauri::IMAGES.1.contains(&ext.as_str())
    };
    let images: Vec<ImageSource> = paths.iter().filter(|p| is_image(p)).cloned().map(ImageSource::Path).collect();
    if images.is_empty() {
        // One at a time: only the first can go into a blank window.
        for doc in paths.into_iter().filter(|p| !is_image(p)) {
            open_here_or_new_window(doc).await;
        }
        return;
    }
    if let Some(ed) = editor() {
        ed.borrow_mut().caret_to_point(x, y);
    }
    add_images(ui, images).await;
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
        // A new, untitled document to fill in.
        t if t.starts_with("new_from:") => {
            let Some(text) = rinee_core::starters::starter(&t["new_from:".len()..]) else { return };
            spawn_local(async move {
                if confirm_discard().await
                    && let Some(ed) = editor()
                {
                    ed.borrow_mut().load(text, None);
                    ed.borrow().focus();
                }
            });
        }
        // Opens as a new, untitled document to read or try things in.
        "help_guide" => spawn_local(async move {
            if confirm_discard().await
                && let Some(ed) = editor()
            {
                ed.borrow_mut().load(rinee_core::GUIDE, None);
                ed.borrow().focus();
            }
        }),
        "help_docs" => spawn_local(tauri::open_url(DOCS_URL)),
        "open" => spawn_local(async move {
            if let Some(path) = tauri::pick_open(tauri::RIN).await {
                open_here_or_new_window(path).await;
            }
        }),
        "save" => spawn_local(async move {
            if save(false).await {
                AUTOSAVE_PAUSED.set(false);
            }
        }),
        "rename" => show_rename(ui),
        "save_as" => spawn_local(async move {
            if save(true).await {
                AUTOSAVE_PAUSED.set(false);
            }
        }),
        "toggle_auto_save" => {
            let on = toggle_setting(AUTOSAVE_KEY);
            show_setting("toggle_auto_save", on);
            apply_setting("toggle_auto_save", on);
            flash(ui, if on { "Auto save on" } else { "Auto save off" }.to_owned());
        }
        "export_pdf" => spawn_local(export_pdf(ui, false)),
        "export_pdf_again" => spawn_local(export_pdf(ui, true)),
        "show_in_folder" => spawn_local(show_in_folder(ui)),
        "revert" => spawn_local(revert(ui)),
        "open_custom_css" => spawn_local(async {
            if let Err(e) = tauri::invoke::<_, ()>("open_custom_css", &()).await {
                tauri::show_error("Cannot open custom.css", &e).await;
            }
        }),
        "print" => spawn_local(print(ui)),
        // Closing the only window quits.
        "quit" => spawn_local(quit()),
        "undo" => ed.borrow_mut().undo(),
        "redo" => ed.borrow_mut().redo(),
        "bold" => fmt(Format::Bold),
        "italic" => fmt(Format::Italic),
        "strike" => fmt(Format::Strike),
        "highlight" => fmt(Format::Highlight),
        "subscript" => fmt(Format::Subscript),
        "superscript" => fmt(Format::Superscript),
        "code" => fmt(Format::Code),
        "math" => fmt(Format::Math),
        "link" => fmt(Format::Link),
        "color" => ui.picker.set(true),
        t if t.starts_with("table_") => {
            use crate::editor::TableOp;
            let op = match t {
                "table_column_before" => TableOp::ColumnBefore,
                "table_column_after" => TableOp::ColumnAfter,
                "table_delete_column" => TableOp::DeleteColumn,
                "table_row_above" => TableOp::RowAbove,
                "table_row_below" => TableOp::RowBelow,
                "table_delete_row" => TableOp::DeleteRow,
                "table_align_left" => TableOp::Align(rinee_core::rinc::ast::Align::Left),
                "table_align_center" => TableOp::Align(rinee_core::rinc::ast::Align::Center),
                "table_align_right" => TableOp::Align(rinee_core::rinc::ast::Align::Right),
                _ => return,
            };
            if !ed.borrow_mut().table_edit(op) {
                flash(ui, "Put the caret in a table. Its header stays first, and its last column stays.".to_owned());
            }
        }
        "format_table" => {
            if !ed.borrow_mut().format_table() {
                flash(
                    ui,
                    "Put the caret in a table to format it. Rows can't have more cells than the header.".to_owned(),
                );
            }
        }
        "toggle_spellcheck" => {
            let on = toggle_setting(SPELL_KEY);
            show_setting("toggle_spellcheck", on);
            apply_setting("toggle_spellcheck", on);
            flash(ui, if on { "Spell checking on" } else { "Spell checking off" }.to_owned());
        }
        "toggle_pair_brackets" => {
            let on = toggle_setting(PAIR_KEY);
            show_setting("toggle_pair_brackets", on);
            apply_setting("toggle_pair_brackets", on);
            flash(ui, if on { "Bracket pairing on" } else { "Bracket pairing off" }.to_owned());
        }
        "zoom_in" => zoom(1),
        "zoom_out" => zoom(-1),
        "zoom_reset" => zoom(0),
        "quick_open" => spawn_local(show_quick_open(ui)),
        "find_in_folder" => show_folder_search(ui),
        "toggle_files" => {
            let open = !ui.files_open.get_untracked();
            ui.files_open.set(open);
            show_setting("toggle_files", open);
            if open {
                request_animation_frame(reveal_current_file);
            }
            if let Some(store) = local_storage() {
                let _ = store.set_item(FILES_KEY, if open { "1" } else { "0" });
            }
        }
        "toggle_outline" => {
            let open = !ui.outline_open.get_untracked();
            ui.outline_open.set(open);
            show_setting("toggle_outline", open);
            if let Some(store) = local_storage() {
                let _ = store.set_item(OUTLINE_KEY, if open { "1" } else { "0" });
            }
        }
        // From the document's right-click menu: a new source, declared in the
        // Sources pane, opened for it.
        "add_source" => {
            show_sources(ui, true);
            edit_source(ui, None, rinee_core::sources::TEMPLATE.to_owned());
        }
        "find" => ui.find.show(false),
        "replace" => ui.find.show(true),
        "find_next" => ui.find.step(false),
        "find_previous" => ui.find.step(true),
        "move_line_up" => ed.borrow_mut().move_lines(true),
        "move_line_down" => ed.borrow_mut().move_lines(false),
        "move_section_up" | "move_section_down" => {
            if !ed.borrow_mut().move_section(id == "move_section_up") {
                flash(ui, "Put the caret in a section with another of its level beside it.".to_owned());
            }
        }
        "insert_image" => spawn_local(async move {
            if let Some(path) = tauri::pick_open(tauri::IMAGES).await {
                add_images(ui, vec![ImageSource::Path(path)]).await;
            }
        }),
        "insert_footnote" => ed.borrow_mut().insert_footnote(),
        "document_info" => ed.borrow_mut().document_info(&today()),
        t if t.starts_with("insert:") => ed.borrow_mut().insert_template(&t["insert:".len()..]),
        "clear_formatting" => ed.borrow_mut().clear_formatting(),
        t if let Some(&theme) = THEMES.iter().find(|&&x| x == t) => {
            if let Some(store) = local_storage() {
                let _ = store.set_item(THEME_KEY, theme);
            }
            apply_theme(theme);
        }
        "select_line" => ed.borrow_mut().select_line(),
        "select_word" => ed.borrow_mut().select_word(),
        "quote" => ed.borrow_mut().line_marker(rinee_core::edit::LineMarker::Quote),
        "bullet_list" => ed.borrow_mut().line_marker(rinee_core::edit::LineMarker::Bullet),
        "numbered_list" => ed.borrow_mut().line_marker(rinee_core::edit::LineMarker::Numbered),
        "task_list" => ed.borrow_mut().line_marker(rinee_core::edit::LineMarker::Task),
        "heading_up" => ed.borrow_mut().shift_heading(true),
        "heading_down" => ed.borrow_mut().shift_heading(false),
        h if h.starts_with("heading_") => {
            if let Ok(level) = h["heading_".len()..].parse() {
                ed.borrow_mut().heading(level);
            }
        }
        // A document's Rename…, from its right click in the Files panel.
        id if let Some(path) = id.strip_prefix("rename:") => show_rename_of(ui, path),
        // A folder's New Document, from its right click in the Files panel.
        id if let Some(dir) = id.strip_prefix("new_in:") => spawn_local(new_document_in(ui, dir.to_owned())),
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
        busy: RwSignal::new(None),
        find: Find {
            open: RwSignal::new(false),
            query: RwSignal::new(String::new()),
            replacement: RwSignal::new(String::new()),
            case_sensitive: RwSignal::new(false),
            whole_word: RwSignal::new(false),
            regex: RwSignal::new(false),
            query_input: NodeRef::new(),
            replace_input: NodeRef::new(),
        },
        outline_open: RwSignal::new(
            local_storage().and_then(|s| s.get_item(OUTLINE_KEY).ok().flatten()).as_deref() == Some("1"),
        ),
        sources_open: RwSignal::new(
            local_storage().and_then(|s| s.get_item(SOURCES_KEY).ok().flatten()).as_deref() == Some("1"),
        ),
        source_editing: RwSignal::new(None),
        source_text: RwSignal::new(String::new()),
        files_open: RwSignal::new(
            local_storage().and_then(|s| s.get_item(FILES_KEY).ok().flatten()).as_deref() == Some("1"),
        ),
        files: RwSignal::new(FileTree::default()),
        files_stale: RwSignal::new(0),
        quick: RwSignal::new(None),
        search: RwSignal::new(None),
        rename: RwSignal::new(None),
    };
    // The documents beside this one, and this one's path, for the Files
    // panel: read again when it opens and when the document is saved or
    // another opened.
    let files = ui.files;
    // Quick Open and Find in Folder take the typing as they open.
    let quick_input = NodeRef::<leptos::html::Input>::new();
    Effect::new(move |_| {
        if ui.quick.with(Option::is_some)
            && let Some(input) = quick_input.get()
        {
            let _ = input.focus();
        }
    });
    // Rename takes the typing with the name selected, the extension not.
    let rename_input = NodeRef::<leptos::html::Input>::new();
    let rename_shown = Memo::new(move |_| ui.rename.with(Option::is_some));
    Effect::new(move |_| {
        if rename_shown.get()
            && let Some(input) = rename_input.get()
        {
            // Set here: the field may not have its value yet.
            let name = ui.rename.with_untracked(|r| r.as_ref().map(|r| r.name.clone())).unwrap_or_default();
            input.set_value(&name);
            let stem = name.rfind('.').filter(|&i| i > 0).unwrap_or(name.len());
            let _ = input.focus();
            let _ = input.set_selection_range(0, name[..stem].encode_utf16().count() as u32);
        }
    });
    let search_input = NodeRef::<leptos::html::Input>::new();
    // As it opens only: not as what is typed changes it.
    let search_shown = Memo::new(move |_| ui.search.with(Option::is_some));
    Effect::new(move |_| {
        if search_shown.get()
            && let Some(input) = search_input.get()
        {
            let _ = input.focus();
            input.select();
        }
    });
    // Bumped when the window comes back, where files may have been added.
    let files_stale = ui.files_stale;
    Effect::new(move |_| {
        if !ui.files_open.get() {
            return;
        }
        ui.file_name.track();
        files_stale.track();
        let path = editor().and_then(|ed| ed.borrow().path().map(str::to_owned));
        spawn_local(async move {
            let Some(path_str) = path.as_deref() else { return files.set(FileTree::default()) };
            // A document opened from a folder within the tree keeps the
            // tree; another gets its own folder's.
            let within = |root: &String| {
                path_str.strip_prefix(root.as_str()).is_some_and(|rest| rest.starts_with(['/', '\\'])) || root == "/"
            };
            let root =
                files.with_untracked(|t| t.root.clone().filter(within)).unwrap_or_else(|| parent_folder(path_str));
            // Folders opened stay open, and are read again, while the root
            // is the same.
            let mut open =
                files.with_untracked(|t| if t.root.as_ref() == Some(&root) { t.open.clone() } else { HashSet::new() });
            // The folders down to this document open, to show it.
            let mut dir = parent_folder(path_str);
            while dir.len() > root.len() && dir.starts_with(root.as_str()) {
                let up = parent_folder(&dir);
                open.insert(std::mem::replace(&mut dir, up));
            }
            let mut folders = HashMap::new();
            for dir in std::iter::once(&root).chain(&open) {
                folders.insert(dir.clone(), list_folder(dir).await);
            }
            // Another document: shown in the panel, if it is out of sight.
            let moved = files.with_untracked(|t| t.current != path);
            files.set(FileTree { root: Some(root), current: path, folders, open });
            if moved {
                request_animation_frame(reveal_current_file);
            }
        });
    });
    apply_zoom(saved_zoom());
    // Only changes to the headings redraw the outline: an entry is drawn
    // from its level, number and title, and its places are read from the
    // status when it is clicked or dropped, so they are those of the text
    // the editor has then.
    let outline = Memo::new(move |_| {
        ui.status.with(|s| s.outline.iter().map(|h| (h.level, h.number.clone(), h.title.clone())).collect::<Vec<_>>())
    });
    let heading = move |i: usize| ui.status.with_untracked(|s| s.outline.get(i).cloned());
    // Dragging an outline entry, with the mouse rather than HTML drag and
    // drop, which the window's file drop takes over on Windows: the section
    // dragged (its index) and where the press began, and where it would
    // land: before that entry, or at the end (`Some(None)`).
    let dragging = RwSignal::new(None::<(usize, f64)>);
    let drop_at = RwSignal::new(None::<Option<usize>>);
    let _drag_move = window_event_listener(leptos::ev::mousemove, move |ev| {
        let Some((_, y0)) = dragging.get_untracked() else { return };
        if drop_at.get_untracked().is_none() && (f64::from(ev.client_y()) - y0).abs() < 4.0 {
            return;
        }
        let under = document().element_from_point(ev.client_x() as f32, ev.client_y() as f32);
        let target = under.and_then(|el| el.closest(".outline-item, .outline-end").ok().flatten());
        drop_at.set(target.map(|el| el.get_attribute("data-index").and_then(|s| s.parse().ok())));
    });
    let _drag_end = window_event_listener(leptos::ev::mouseup, move |_| {
        let (Some((from, _)), Some(to)) = (dragging.get_untracked(), drop_at.get_untracked()) else {
            dragging.set(None);
            return;
        };
        dragging.set(None);
        drop_at.set(None);
        let Some(from) = heading(from) else { return };
        let to = match to {
            Some(i) => match heading(i) {
                Some(h) => Some(h.start),
                None => return,
            },
            None => None,
        };
        if let Some(ed) = editor() {
            ed.borrow_mut().move_section_to(from.start, to);
        }
    });
    // The sidebars' widths, and the edge being dragged: that sidebar's
    // width and key, where the press began and the width then.
    let files_width = RwSignal::new(saved_width(FILES_WIDTH_KEY));
    let outline_width = RwSignal::new(saved_width(OUTLINE_WIDTH_KEY));
    let sources_width = RwSignal::new(saved_width(SOURCES_WIDTH_KEY));
    let resizing = RwSignal::new(None::<(RwSignal<f64>, &'static str, f64, f64)>);
    // Dragged well past its narrowest, a sidebar is hidden on letting go,
    // dimmed until then.
    let collapsing = RwSignal::new(false);
    let _resize_move = window_event_listener(leptos::ev::mousemove, move |ev| {
        let Some((width, key, x0, w0)) = resizing.get_untracked() else { return };
        let moved = f64::from(ev.client_x()) - x0;
        let wanted = if at_right(key) { w0 - moved } else { w0 + moved };
        collapsing.set(wanted < SIDEBAR_COLLAPSE);
        width.set(fit_width(key, wanted));
    });
    let _resize_end = window_event_listener(leptos::ev::mouseup, move |_| {
        let Some((width, key, _, w0)) = resizing.get_untracked() else { return };
        resizing.set(None);
        if collapsing.get_untracked() {
            // Hidden, as its menu command does, to open at its width before.
            collapsing.set(false);
            width.set(w0);
            match key {
                FILES_WIDTH_KEY => on_menu(ui, "toggle_files"),
                OUTLINE_WIDTH_KEY => on_menu(ui, "toggle_outline"),
                _ => show_sources(ui, false),
            }
            return;
        }
        set_width(width, key, width.get_untracked());
    });
    // A sidebar's inner edge (the Sources pane's left one): dragged, or with
    // the arrow keys, it sets the width; a double click brings back the
    // usual one.
    let edge = move |width: RwSignal<f64>, key: &'static str, label: &'static str| {
        let right = at_right(key);
        let title = if right {
            "Drag to resize, or to the right to hide. Double-click for the usual width."
        } else {
            "Drag to resize, or to the left to hide. Double-click for the usual width."
        };
        view! {
            <div class="sidebar-edge" role="separator" aria-orientation="vertical" aria-label=label tabindex="0" title=title
                aria-valuemin=SIDEBAR_MIN aria-valuemax=move || fit_width(key, f64::INFINITY) aria-valuenow=move || width.get()
                class:active=move || resizing.with(|r| r.is_some_and(|r| r.0 == width))
                on:mousedown=move |ev| {
                    ev.prevent_default();
                    // From the width it shows, which a narrow window may
                    // have made less than its own.
                    let shown = ev
                        .current_target()
                        .and_then(|t| wasm_bindgen::JsCast::dyn_into::<web_sys::Element>(t).ok())
                        .and_then(|edge| if right { edge.next_element_sibling() } else { edge.previous_element_sibling() })
                        .map_or_else(|| width.get_untracked(), |bar| bar.get_bounding_client_rect().width().round());
                    resizing.set(Some((width, key, f64::from(ev.client_x()), shown)));
                }
                on:dblclick=move |_| set_width(width, key, usual_width(key))
                on:keydown=move |ev: web_sys::KeyboardEvent| {
                    let step = match ev.key().as_str() {
                        "ArrowLeft" => -16.0,
                        "ArrowRight" => 16.0,
                        _ => return,
                    };
                    let step = if right { -step } else { step };
                    ev.prevent_default();
                    set_width(width, key, width.get_untracked() + step);
                }></div>
        }
    };
    let section = Memo::new(move |_| ui.status.with(|s| s.section));
    let sources = Memo::new(move |_| ui.status.with(|s| s.sources.clone()));
    let sources_query = RwSignal::new(String::new());
    let (source_editing, source_text) = (ui.source_editing, ui.source_text);
    let open_source = move |id: Option<String>, text: String| edit_source(ui, id, text);
    let close_source = move || {
        source_editing.set(None);
        if let Some(ed) = editor() {
            ed.borrow().focus();
        }
    };
    let save_source = move || {
        let (Some(target), Some(ed)) = (source_editing.get_untracked(), editor()) else { return };
        let text = source_text.get_untracked();
        if text.trim().is_empty() {
            return;
        }
        if !ed.borrow_mut().set_source(target.as_deref(), text.trim()) {
            flash(ui, format!("The source “{}” is no longer in the document.", target.unwrap_or_default()));
        }
        close_source();
    };
    let source_form = move |id: Option<String>| {
        let actions = id.map(|id| {
            let (go, gone) = (id.clone(), id);
            view! {
                <button class="source-goto" on:click=move |_| {
                    source_editing.set(None);
                    if let Some(ed) = editor() { ed.borrow_mut().go_to_source(&go); }
                }>"Show"</button>
                <button class="source-remove" title="Remove this source (⌘Z brings it back)" on:click=move |_| {
                    if let Some(ed) = editor() { ed.borrow_mut().remove_source(&gone); }
                    close_source();
                }>"Remove"</button>
            }
        });
        view! {
            <div class="source-form">
                <textarea class="source-text" rows="6" aria-label="Source declaration" spellcheck="false"
                    autocomplete="off" autocapitalize="off" use:no_autocorrect
                    prop:value=source_text.get_untracked()
                    on:input=move |e| source_text.set(event_target_value(&e))
                    on:keydown=move |e: web_sys::KeyboardEvent| match e.key().as_str() {
                        "Enter" if e.meta_key() || e.ctrl_key() => { e.prevent_default(); save_source(); }
                        "Escape" => { e.prevent_default(); close_source(); }
                        _ => {}
                    }></textarea>
                <div class="source-actions">
                    <button class="source-save" title="Save (⌘↩)" on:click=move |_| save_source()>"Save"</button>
                    <button class="source-cancel" title="Cancel (Esc)" on:click=move |_| close_source()>"Cancel"</button>
                    {actions}
                </div>
            </div>
        }
    };
    // The outline follows the caret: its section is kept in sight.
    Effect::new(move |_| {
        section.track();
        if ui.outline_open.get() {
            request_animation_frame(|| reveal_current("nav.outline:not(.files)"));
        }
    });
    // The suggestions apart from the picked one: the list is built once per
    // set of them, so moving the pick keeps where it is scrolled.
    let suggestions = Memo::new(move |_| ui.status.with(|s| s.completion.as_ref().map(|c| c.items.clone())));
    let picked = Memo::new(move |_| ui.status.with(|s| s.completion.as_ref().map(|c| c.selected)));
    // Where to show it: below the caret, once the frame's layout settled.
    let completion_at = RwSignal::new(None::<(f64, f64)>);
    Effect::new(move |_| {
        if suggestions.with(Option::is_some) {
            request_animation_frame(move || {
                completion_at.set(crate::editor::caret_rect().map(|r| (r.left(), r.bottom())));
            });
        } else {
            completion_at.set(None);
        }
    });
    // A screen reader in the editor hears the picked suggestion as the
    // arrows move: the editor points at it while the list is shown.
    Effect::new(move |_| {
        let shown = completion_at.get().and(picked.get());
        let Some(el) = document().query_selector(".editor").ok().flatten() else { return };
        match shown {
            Some(i) => {
                el.set_attribute("aria-controls", "completion-list").ok();
                el.set_attribute("aria-activedescendant", &format!("completion-item-{i}")).ok();
            }
            None => {
                el.remove_attribute("aria-controls").ok();
                el.remove_attribute("aria-activedescendant").ok();
            }
        }
    });
    // The picked suggestion stays in sight as the arrows move it, once the
    // list is built.
    Effect::new(move |_| {
        if let Some(i) = completion_at.get().and(picked.get()) {
            request_animation_frame(move || reveal_suggestion(i));
        }
    });
    let find = ui.find;

    // The menu ticks the sidebars this window shows, once it is in front.
    let show_sidebars = move || {
        show_setting("toggle_files", ui.files_open.get_untracked());
        show_setting("toggle_outline", ui.outline_open.get_untracked());
    };
    show_sidebars();
    let _focus = window_event_listener(leptos::ev::focus, move |_| {
        show_sidebars();
        spawn_local(check_disk(ui));
        // Charts' files may have changed while the window was away.
        if let Some(Ok(mut ed)) = editor().as_ref().map(|ed| ed.try_borrow_mut()) {
            ed.revisit_data();
        }
        files_stale.update(|n| *n += 1);
        spawn_local(load_custom_css());
    });

    // Outside the app (in a browser) no native menu provides these.
    let _keys = window_event_listener(leptos::ev::keydown, move |e| {
        let cmd = e.meta_key() || e.ctrl_key();
        let id = match (e.key().to_lowercase().as_str(), cmd, e.shift_key(), e.alt_key()) {
            ("escape", false, false, false) if find.open.get_untracked() => {
                find.close();
                return e.prevent_default();
            }
            _ if tauri::available() => return,
            ("f", true, false, false) => "find",
            ("f", true, false, true) | ("ƒ", true, false, true) => "replace",
            ("g", true, false, _) => "find_next",
            ("g", true, true, _) => "find_previous",
            ("o", true, true, false) => "toggle_outline",
            ("=" | "+", true, _, false) => "zoom_in",
            ("-", true, false, false) => "zoom_out",
            ("0" | ")", true, true, false) => "zoom_reset",
            // Option+T types "†" on a Mac keyboard.
            ("t", true, false, true) | ("†", true, false, true) => "format_table",
            ("arrowup", false, false, true) => "move_line_up",
            ("arrowdown", false, false, true) => "move_line_down",
            ("arrowup", true, false, true) => "move_section_up",
            ("arrowdown", true, false, true) => "move_section_down",
            _ => return,
        };
        e.prevent_default();
        on_menu(ui, id);
    });
    let surface = NodeRef::<leptos::html::Div>::new();

    Effect::new(move |_| {
        let Some(el) = surface.get() else { return };
        if editor().is_some() {
            return;
        }
        let ed = Editor::attach(el.into());
        ed.borrow().set_spellcheck(setting_on(SPELL_KEY));
        ed.borrow_mut().set_pair_brackets(setting_on(PAIR_KEY));
        apply_theme(saved_theme());
        spawn_local(load_custom_css());
        show_setting("toggle_spellcheck", setting_on(SPELL_KEY));
        show_setting("toggle_pair_brackets", setting_on(PAIR_KEY));
        show_setting("toggle_auto_save", setting_on(AUTOSAVE_KEY));
        // Called while the editor is borrowed: must not touch it.
        let last = Rc::new(RefCell::new(None::<(bool, Option<String>)>));
        let recovered = Rc::new(RefCell::new(String::new()));
        let pending = Rc::new(std::cell::Cell::new(0u32));
        ed.borrow_mut().set_status_listener(Rc::new(move |s: Status| {
            let key = (s.dirty, s.path.clone());
            if s.dirty {
                // Debounced: only the last change in a burst saves.
                let generation = pending.get().wrapping_add(1);
                pending.set(generation);
                let (pending, recovered) = (pending.clone(), recovered.clone());
                set_timeout(
                    move || {
                        if pending.get() == generation {
                            spawn_local(save_recovery(recovered));
                            spawn_local(auto_save());
                        }
                    },
                    RECOVERY_DELAY,
                );
            } else if last.borrow().as_ref().is_some_and(|(dirty, _)| *dirty) {
                recovered.borrow_mut().clear();
                spawn_local(clear_recovery());
            }
            if last.borrow().as_ref() != Some(&key) {
                // A document opened or saved elsewhere.
                set_title(ui, key.1.as_deref(), key.0);
                let (dirty, path) = key.clone();
                *last.borrow_mut() = Some(key);
                spawn_local(async move {
                    #[derive(Serialize)]
                    struct Args {
                        dirty: bool,
                        path: Option<String>,
                    }
                    let _: Result<(), _> = tauri::invoke("set_document", &Args { dirty, path }).await;
                });
            }
            ui.status.set(s);
        }));
        ed.borrow_mut().set_image_paste_listener(Rc::new(move |files| {
            spawn_local(add_images(ui, files.into_iter().map(ImageSource::File).collect()));
        }));
        EDITOR.with(|e| *e.borrow_mut() = Some(ed.clone()));
        ed.borrow().focus();

        tauri::listen("menu", move |payload| {
            if let Some(id) = payload.as_string() {
                on_menu(ui, &id);
            }
        });
        tauri::listen("tauri://drag-drop", move |payload| on_drop(ui, payload));
        tauri::listen("close-requested", move |_| {
            spawn_local(async {
                close_window().await;
            })
        });
        // Settings are the app's: follow one changed in another window.
        tauri::listen("setting", move |payload| {
            #[derive(serde::Deserialize)]
            struct Setting {
                id: String,
                checked: bool,
            }
            if let Ok(s) = serde_wasm_bindgen::from_value::<Setting>(payload) {
                apply_setting(&s.id, s.checked);
            }
        });
        tauri::listen("open-file", move |payload| {
            if let Some(path) = payload.as_string() {
                spawn_local(open_here_or_new_window(path));
            }
        });
        spawn_local(async move {
            // A file to open goes to a new window if restored work is here.
            restore_recovery().await;
            if let Ok(Some(path)) = tauri::invoke::<_, Option<String>>("take_pending_open", &()).await {
                open_here_or_new_window(path).await;
            }
        });
    });

    let hex = RwSignal::new(String::new());
    let background = RwSignal::new(false);
    let apply_color = move |value: String| match rinee_core::color::parse(&value) {
        Some(c) => {
            if let Some(ed) = editor() {
                ed.borrow_mut().color(c, background.get_untracked());
                ed.borrow().focus();
            }
            ui.picker.set(false);
        }
        None => flash(ui, format!("“{value}” is not a color")),
    };

    view! {
        <div class="app" class:resizing=move || resizing.with(Option::is_some) class:collapsing=move || collapsing.get()>
            <div class="main">
                <Show when=move || ui.files_open.get()>
                    <nav class="outline files" aria-label="Files" style=move || format!("width:{}px", files_width.get())
                        on:keydown=move |ev| sidebar_key(&ev) on:mousedown=sidebar_mouse>
                        {move || {
                            let tree = files.get();
                            match &tree.root {
                                Some(root) => {
                                    let dir = root.clone();
                                    view! {
                                        {folder_view(&tree, root, 0, files)}
                                        <button class="files-new" title="A new document in this folder"
                                            on:click=move |_| spawn_local(new_document_in(ui, dir.clone()))>
                                            "+ New Document"
                                        </button>
                                    }.into_any()
                                }
                                None => view! { <p class="outline-empty">"Save the document to see the files beside it."</p> }.into_any(),
                            }
                        }}
                    </nav>
                    {edge(files_width, FILES_WIDTH_KEY, "Files width")}
                </Show>
                <Show when=move || ui.outline_open.get()>
                    <nav class="outline" aria-label="Outline" style=move || format!("width:{}px", outline_width.get())
                        on:keydown=move |ev| sidebar_key(&ev) on:mousedown=sidebar_mouse>
                        {move || {
                            let entries = outline.get();
                            if entries.is_empty() {
                                return view! { <p class="outline-empty">"Headings appear here."</p> }.into_any();
                            }
                            entries
                                .into_iter()
                                .enumerate()
                                .map(|(i, (level, number, title))| {
                                    let indent = format!("padding-left:{}px", 10 + 14 * (usize::from(level).max(1) - 1));
                                    let tip = title.clone();
                                    view! {
                                        <button class="outline-item" style=indent title=tip data-index=i
                                            class:current=move || section.get() == Some(i)
                                            aria-current=move || (section.get() == Some(i)).then_some("location")
                                            // As in the Files panel: Tab's one stop, the current section
                                            // (or the first, above them all).
                                            tabindex=move || if section.get().unwrap_or(0) == i { "0" } else { "-1" }
                                            class:drop-before=move || drop_at.get() == Some(Some(i))
                                            on:mousedown=move |ev| {
                                                ev.prevent_default();
                                                dragging.set(Some((i, f64::from(ev.client_y()))));
                                            }
                                            // A drag is not a click.
                                            on:click=move |_| {
                                                if drop_at.get_untracked().is_none() && let (Some(ed), Some(h)) = (editor(), heading(i)) {
                                                    ed.borrow_mut().go_to_anchor(h.text_start);
                                                }
                                            }>
                                            {number.map(|n| view! { <span class="outline-num">{n}</span> })}
                                            {title}
                                        </button>
                                    }
                                })
                                .collect_view()
                                .into_any()
                        }}
                        // Dropping below the last entry moves a section to the end.
                        <div class="outline-end" class:drop-before=move || drop_at.get() == Some(None)></div>
                    </nav>
                    {edge(outline_width, OUTLINE_WIDTH_KEY, "Outline width")}
                </Show>
                <div class="scroller" on:contextmenu=editor_menu>
                    <div class="editor" node_ref=surface></div>
                </div>
                <Show when=move || ui.sources_open.get()>
                    {edge(sources_width, SOURCES_WIDTH_KEY, "Sources width")}
                    <aside class="sources" aria-label="Sources" style=move || format!("width:{}px", sources_width.get())>
                        <input class="sources-search" type="search" placeholder="Search sources" aria-label="Search sources"
                            autocomplete="off" autocapitalize="off" spellcheck="false" use:no_autocorrect
                            prop:value=move || sources_query.get()
                            on:input=move |e| sources_query.set(event_target_value(&e))/>
                        <button class="sources-add" title="Declare a new source"
                            on:click=move |_| open_source(None, rinee_core::sources::TEMPLATE.to_owned())>
                            "+ New Source"
                        </button>
                        {move || {
                            let editing = source_editing.get();
                            let all = sources.get();
                            let new_form = (editing == Some(None)).then(|| source_form(None));
                            if all.is_empty() {
                                return view! {
                                    {new_form}
                                    <p class="outline-empty">"Sources declared with @source(…), at the document’s start, appear here."</p>
                                }.into_any();
                            }
                            let query = sources_query.get();
                            let shown: Vec<_> = all.into_iter().filter(|s| s.matches(&query)).collect();
                            let none = shown.is_empty().then(|| view! { <p class="outline-empty">"No source matches."</p> });
                            let items = shown
                                .into_iter()
                                .map(|s| {
                                    let errors = (!s.errors.is_empty()).then(|| view! {
                                        <ul class="source-errors">{s.errors.into_iter().map(|e| view! { <li>{e}</li> }).collect_view()}</ul>
                                    });
                                    if editing.as_ref().is_some_and(|e| e.as_deref() == Some(s.id.as_str())) {
                                        return view! { {source_form(Some(s.id))} {errors} }.into_any();
                                    }
                                    let (id, declaration) = (s.id.clone(), s.declaration.clone());
                                    view! {
                                        <button class="source-item" class:uncited=!s.cited title="Edit this source"
                                            on:click=move |_| open_source(Some(id.clone()), declaration.clone())>
                                            <span class="source-id">{s.id}</span>
                                            {(!s.cited).then(|| view! { <span class="source-uncited">"not cited"</span> })}
                                            <span class="source-entry">{s.entry}</span>
                                        </button>
                                        {errors}
                                    }.into_any()
                                })
                                .collect_view();
                            view! { {new_form} {items} {none} }.into_any()
                        }}
                    </aside>
                </Show>
            </div>
            <Show when=move || ui.rename.with(Option::is_some)>
                <div class="picker quick" role="dialog" aria-label="Rename">
                    <input class="picker-hex quick-input rename-input" aria-label="New name" node_ref=rename_input
                        autocomplete="off" autocapitalize="off" spellcheck="false" use:no_autocorrect
                        prop:value=move || ui.rename.with(|r| r.as_ref().map(|r| r.name.clone()).unwrap_or_default())
                        on:input=move |e| {
                            let name = event_target_value(&e);
                            ui.rename.update(|r| if let Some(r) = r { r.name = name; r.error = None; });
                        }
                        on:keydown=move |e: web_sys::KeyboardEvent| match e.key().as_str() {
                            "Enter" => { e.prevent_default(); close_rename(ui, true); }
                            "Escape" => close_rename(ui, false),
                            _ => {}
                        }/>
                    {move || ui.rename.with(|r| r.as_ref().and_then(|r| r.error.clone())).map(|e| view! {
                        <p class="quick-empty rename-error" role="alert">{e}</p>
                    })}
                </div>
            </Show>
            <Show when=move || ui.search.with(Option::is_some)>
                <div class="picker quick" role="dialog" aria-label="Find in Folder">
                    <input class="picker-hex quick-input search-input" placeholder="Find in this folder" node_ref=search_input
                        role="combobox" aria-label="Find in this folder" aria-expanded="true" aria-controls="search-list"
                        aria-activedescendant=move || ui.search.with(|s| s.as_ref().filter(|s| !s.hits.is_empty()).map(|s| format!("search-item-{}", s.pick)))
                        autocomplete="off" autocapitalize="off" spellcheck="false" use:no_autocorrect
                        prop:value=move || ui.search.with(|s| s.as_ref().map(|s| s.query.clone()).unwrap_or_default())
                        on:input=move |e| {
                            let query = event_target_value(&e);
                            ui.search.update(|s| if let Some(s) = s { s.query = query; });
                            search_folder_soon(ui);
                        }
                        on:keydown=move |e: web_sys::KeyboardEvent| {
                            let count = ui.search.with_untracked(|s| s.as_ref().map_or(0, |s| s.hits.len()));
                            match e.key().as_str() {
                                "ArrowDown" | "ArrowUp" => {
                                    e.prevent_default();
                                    let down = e.key() == "ArrowDown";
                                    ui.search.update(|s| if let Some(s) = s {
                                        s.pick = if down { (s.pick + 1).min(count.saturating_sub(1)) } else { s.pick.saturating_sub(1) };
                                    });
                                    if let Some(el) = document().query_selector(".quick-item.picked").ok().flatten() {
                                        el.scroll_into_view_with_bool(false);
                                    }
                                }
                                "Enter" => {
                                    // Not on to the document opened.
                                    e.prevent_default();
                                    let hit = ui.search.with_untracked(|s| s.as_ref().and_then(|s| s.hits.get(s.pick).cloned()));
                                    if hit.is_some() { close_folder_search(ui, hit); }
                                }
                                "Escape" => close_folder_search(ui, None),
                                _ => {}
                            }
                        }/>
                    <div class="quick-list" id="search-list" role="listbox" aria-label="Lines found">
                        {move || {
                            let Some(s) = ui.search.get() else { return ().into_any() };
                            match s.searched.as_deref() {
                                None => return ().into_any(),
                                Some(q) if q.trim().is_empty() => return ().into_any(),
                                Some(_) if s.hits.is_empty() => {
                                    return view! { <p class="quick-empty">"Found in no document"</p> }.into_any();
                                }
                                Some(_) => {}
                            }
                            s.hits.iter().cloned().enumerate().map(|(i, hit)| {
                                let place = format!("{}:{}", rinee_core::quick_open::relative(&hit.path, &s.root), hit.line);
                                let text = hit.text.clone();
                                view! {
                                    <button class="quick-item search-hit" class:picked=i == s.pick title=hit.path.clone()
                                        id=format!("search-item-{i}") role="option" aria-selected=(i == s.pick).to_string()
                                        on:mousedown=|e| e.prevent_default()
                                        on:click=move |_| close_folder_search(ui, Some(hit.clone()))>
                                        <span class="search-place">{place}</span>
                                        <span class="search-text">{text}</span>
                                    </button>
                                }
                            }).collect_view().into_any()
                        }}
                    </div>
                </div>
            </Show>
            <Show when=move || ui.quick.with(Option::is_some)>
                <div class="picker quick" role="dialog" aria-label="Quick Open">
                    <input class="picker-hex quick-input" placeholder="Open a document by name" node_ref=quick_input
                        role="combobox" aria-label="Open a document by name" aria-expanded="true" aria-controls="quick-list"
                        aria-activedescendant=move || ui.quick.with(|q| q.as_ref().filter(|q| !q.matches().is_empty()).map(|q| format!("quick-item-{}", q.pick)))
                        autocomplete="off" autocapitalize="off" spellcheck="false" use:no_autocorrect
                        prop:value=move || ui.quick.with(|q| q.as_ref().map(|q| q.query.clone()).unwrap_or_default())
                        on:input=move |e| {
                            let query = event_target_value(&e);
                            ui.quick.update(|q| if let Some(q) = q { q.query = query; q.pick = 0; });
                        }
                        on:keydown=move |e: web_sys::KeyboardEvent| {
                            let shown = ui.quick.with_untracked(|q| q.as_ref().map(QuickOpen::matches).unwrap_or_default());
                            match e.key().as_str() {
                                "ArrowDown" | "ArrowUp" => {
                                    e.prevent_default();
                                    let down = e.key() == "ArrowDown";
                                    ui.quick.update(|q| if let Some(q) = q {
                                        q.pick = if down { (q.pick + 1).min(shown.len().saturating_sub(1)) } else { q.pick.saturating_sub(1) };
                                    });
                                }
                                "Enter" => {
                                    // Not on to the document opened.
                                    e.prevent_default();
                                    let pick = ui.quick.with_untracked(|q| q.as_ref().map_or(0, |q| q.pick));
                                    if let Some(p) = shown.get(pick) { close_quick_open(ui, Some(p.clone())); }
                                }
                                "Escape" => close_quick_open(ui, None),
                                _ => {}
                            }
                        }/>
                    <div class="quick-list" id="quick-list" role="listbox" aria-label="Documents">
                        {move || {
                            let Some(q) = ui.quick.get() else { return ().into_any() };
                            let shown = q.matches();
                            if shown.is_empty() {
                                return view! { <p class="quick-empty">"No document matches"</p> }.into_any();
                            }
                            shown.into_iter().enumerate().map(|(i, path)| {
                                let rel = rinee_core::quick_open::relative(&path, &q.root).to_owned();
                                view! {
                                    <button class="quick-item" class:picked=i == q.pick title=path.clone()
                                        id=format!("quick-item-{i}") role="option" aria-selected=(i == q.pick).to_string()
                                        on:mousedown=|e| e.prevent_default()
                                        on:click=move |_| close_quick_open(ui, Some(path.clone()))>
                                        {rel}
                                    </button>
                                }
                            }).collect_view().into_any()
                        }}
                    </div>
                </div>
            </Show>
            <Show when=move || ui.picker.get()>
                <div class="picker" role="dialog" aria-label="Text Color" on:mousedown=|e| {
                    // Keep the editor's selection while picking.
                    let tag = event_target::<web_sys::Element>(&e).tag_name();
                    if tag != "INPUT" { e.prevent_default(); }
                }>
                    <div class="picker-row">
                        {SWATCHES.iter().map(|(name, value)| {
                            let value = value.to_string();
                            let style = format!("background:{value}");
                            view! {
                                <button class="swatch" title=*name aria-label=*name style=style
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
                        <input class="picker-hex" placeholder="#hex, rgb(), name" aria-label="Color"
                            autocomplete="off" autocapitalize="off" spellcheck="false" use:no_autocorrect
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
            <Show when=move || find.open.get()>
                <div class="findbar" role="search">
                    <div class="find-row">
                        <input class="find-input" placeholder="Find" aria-label="Find" node_ref=find.query_input
                            autocomplete="off" autocapitalize="off" spellcheck="false" use:no_autocorrect
                            prop:value=move || find.query.get()
                            on:input=move |e| { find.query.set(event_target_value(&e)); find.run(); }
                            on:keydown=move |e: web_sys::KeyboardEvent| {
                                if e.key() == "Enter" { e.prevent_default(); find.step(e.shift_key()); }
                            }/>
                        // Read out as it changes: the count, or why the query is wrong.
                        <span class="find-count" role="status" aria-live="polite">
                            {move || {
                                let s = ui.status.get().find;
                                let opts = FindOptions { regex: find.regex.get(), ..find.options() };
                                if let Some(e) = rinee_core::find::query_error(&find.query.get(), opts) {
                                    return e;
                                }
                                match (s.current, s.total) {
                                    _ if find.query.get().is_empty() => String::new(),
                                    (_, 0) => "No results".to_owned(),
                                    (Some(i), n) => format!("{} of {n}", i + 1),
                                    (None, n) => format!("{n} found"),
                                }
                            }}
                        </span>
                        <button class="find-opt" title="Match case" aria-label="Match case"
                            aria-pressed=move || find.case_sensitive.get().to_string()
                            class:active=move || find.case_sensitive.get()
                            on:click=move |_| { find.case_sensitive.update(|v| *v = !*v); find.run(); }>"Aa"</button>
                        <button class="find-opt" title="Whole word" aria-label="Whole word"
                            aria-pressed=move || find.whole_word.get().to_string()
                            class:active=move || find.whole_word.get()
                            on:click=move |_| { find.whole_word.update(|v| *v = !*v); find.run(); }>"W"</button>
                        <button class="find-opt" title="Regular expression: replace with $1 for a group"
                            aria-label="Regular expression" aria-pressed=move || find.regex.get().to_string()
                            class:active=move || find.regex.get()
                            on:click=move |_| { find.regex.update(|v| *v = !*v); find.run(); }>".*"</button>
                        <button class="find-btn" title="Previous (⇧⏎)" aria-label="Previous match" on:click=move |_| find.step(true)>"↑"</button>
                        <button class="find-btn" title="Next (⏎)" aria-label="Next match" on:click=move |_| find.step(false)>"↓"</button>
                        <button class="find-btn" title="Close (Esc)" aria-label="Close Find" on:click=move |_| find.close()>"×"</button>
                    </div>
                    <div class="find-row">
                        <input class="find-input" placeholder="Replace" aria-label="Replace with" node_ref=find.replace_input
                            autocomplete="off" autocapitalize="off" spellcheck="false" use:no_autocorrect
                            prop:value=move || find.replacement.get()
                            on:input=move |e| find.replacement.set(event_target_value(&e))
                            on:keydown=move |e: web_sys::KeyboardEvent| {
                                if e.key() == "Enter" {
                                    e.prevent_default();
                                    if let Some(ed) = editor() {
                                        let text = find.replacement.get_untracked();
                                        if e.meta_key() || e.ctrl_key() || e.alt_key() {
                                            let n = ed.borrow_mut().replace_all(&text);
                                            flash(ui, format!("Replaced {n}"));
                                        } else {
                                            ed.borrow_mut().replace_match(&text);
                                        }
                                    }
                                }
                            }/>
                        <button class="find-btn wide" on:click=move |_| {
                            if let Some(ed) = editor() { ed.borrow_mut().replace_match(&find.replacement.get_untracked()); }
                        }>"Replace"</button>
                        <button class="find-btn wide" title="Replace all (⌘⏎)" aria-label="Replace all" on:click=move |_| {
                            if let Some(ed) = editor() {
                                let n = ed.borrow_mut().replace_all(&find.replacement.get_untracked());
                                flash(ui, format!("Replaced {n}"));
                            }
                        }>"All"</button>
                    </div>
                </div>
            </Show>
            {move || {
                let (x, y) = completion_at.get()?;
                suggestions.get().map(|items| {
                    let style = format!("left:{x}px;top:{}px", y + 4.0);
                    view! {
                        <ul class="completion" id="completion-list" style=style role="listbox" aria-label="Suggestions">
                            {items
                                .into_iter()
                                .enumerate()
                                .map(|(i, (label, text))| {
                                    let on = move || picked.get() == Some(i);
                                    view! {
                                        <li role="option" id=format!("completion-item-{i}") class:selected=on aria-selected=move || on().to_string()
                                            on:mousedown=move |ev| {
                                                ev.prevent_default();
                                                if let Some(ed) = editor() {
                                                    ed.borrow_mut().accept_completion(i);
                                                }
                                            }>
                                            <span class="completion-label">{label}</span>
                                            <span class="completion-text">{text}</span>
                                        </li>
                                    }
                                })
                                .collect_view()}
                        </ul>
                    }
                })
            }}
            <crate::update::Notice/>
            <footer class="status">
                // The Files sidebar, shown or hidden as View › Files does.
                <button class="status-sidebar" class:on=move || ui.files_open.get()
                    aria-pressed=move || if ui.files_open.get() { "true" } else { "false" }
                    aria-label="Files sidebar"
                    title=move || if ui.files_open.get() { "Hide the Files sidebar (⇧⌘F)" } else { "Show the Files sidebar (⇧⌘F)" }
                    on:mousedown=|ev| ev.prevent_default()
                    on:click=move |_| on_menu(ui, "toggle_files")>
                    <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
                        <rect x="1.5" y="2.5" width="13" height="11" rx="2" fill="none" stroke="currentColor"/>
                        <path d="M6 2.5v11" stroke="currentColor"/>
                        <path class="status-sidebar-fill" d="M2.5 4.5h2.5v7H2.5z" fill="currentColor"/>
                    </svg>
                </button>
                <span class="status-file">
                    {move || ui.file_name.get()}
                    {move || if ui.status.get().dirty { " • edited" } else { "" }}
                </span>
                <span class="status-msg">
                    {move || ui.busy.get().map(str::to_owned).or_else(|| ui.message.get())}
                </span>
                {move || {
                    let s = ui.status.get();
                    let count = |n: usize, one: &str| match n {
                        0 => None,
                        1 => Some(format!("1 {one}")),
                        n => Some(format!("{n} {one}s")),
                    };
                    let parts: Vec<String> = [count(s.errors, "error"), count(s.warnings, "warning")].into_iter().flatten().collect();
                    let errors = s.errors > 0;
                    (!parts.is_empty()).then(|| view! {
                        <button class="status-problems" class:errors=errors
                            title="Show the next error or warning"
                            on:mousedown=|ev| ev.prevent_default()
                            on:click=move |_| next_diagnostic(ui)>
                            {parts.join(" · ")}
                        </button>
                    })
                }}
                <span class="status-count">
                    {move || {
                        let s = ui.status.get();
                        let plural = |n: usize, one: &str, many: &str| if n == 1 { one.to_owned() } else { many.to_owned() };
                        let words = plural(s.words, "word", "words");
                        let chars = format!("{} {}", s.chars, plural(s.chars, "character", "characters"));
                        match s.selected_words {
                            0 => format!("{} {words} · {chars}", s.words),
                            n => format!("{n} of {} {words} · {chars}", s.words),
                        }
                    }}
                </span>
                // The Sources pane, at the right, as the Files button is at the left.
                <button class="status-sidebar status-sources" class:on=move || ui.sources_open.get()
                    aria-pressed=move || if ui.sources_open.get() { "true" } else { "false" }
                    aria-label="Sources pane"
                    title=move || if ui.sources_open.get() { "Hide the Sources pane" } else { "Show the Sources pane" }
                    on:mousedown=|ev| ev.prevent_default()
                    on:click=move |_| show_sources(ui, !ui.sources_open.get_untracked())>
                    <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
                        <rect x="1.5" y="2.5" width="13" height="11" rx="2" fill="none" stroke="currentColor"/>
                        <path d="M10 2.5v11" stroke="currentColor"/>
                        <path class="status-sidebar-fill" d="M11 4.5h2.5v7H11z" fill="currentColor"/>
                    </svg>
                </button>
            </footer>
        </div>
    }
}

/// Opens source `id`'s declaration, `text`, to be edited in the Sources
/// pane (a new one's with no `id`), the typing going there.
fn edit_source(ui: Ui, id: Option<String>, text: String) {
    ui.source_text.set(text);
    let new = id.is_none();
    ui.source_editing.set(Some(id));
    request_animation_frame(move || {
        let Some(el) = document().query_selector(".source-text").ok().flatten() else { return };
        let area: web_sys::HtmlTextAreaElement = wasm_bindgen::JsCast::unchecked_into(el);
        let _ = area.focus();
        // A new source's id, to be typed over.
        if new {
            let _ = area.set_selection_range(8, 10);
        }
    });
}

/// Shows or hides the Sources pane, and remembers which for next time.
fn show_sources(ui: Ui, open: bool) {
    // The typing goes back to the document from a pane closing around it.
    if !open
        && document().active_element().is_some_and(|el| el.closest(".sources").ok().flatten().is_some())
        && let Some(ed) = editor()
    {
        ed.borrow().focus();
    }
    ui.sources_open.set(open);
    if let Some(store) = local_storage() {
        let _ = store.set_item(SOURCES_KEY, if open { "1" } else { "0" });
    }
}

/// Hooks for end-to-end tests (see `e2e/`).
pub mod testing {
    use super::editor;

    pub fn text() -> String {
        editor().map(|e| e.borrow().text()).unwrap_or_default()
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
