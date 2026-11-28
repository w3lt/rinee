mod drop;
mod files;
#[cfg(test)]
mod ipc_tests;
pub mod menu;
mod print;
mod recent;
mod recovery;
mod search;
mod theme;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use rinee_pdf::Compiler;
use serde::Serialize;
use tauri::{Emitter, Manager, Runtime, State, WindowEvent};

/// Loaded once: scanning system fonts takes a moment, so it starts at launch.
static COMPILER: LazyLock<Compiler> = LazyLock::new(Compiler::new);

const MATH_CACHE_LIMIT: usize = 4000;

#[derive(Default)]
struct AppState {
    /// The windows with unsaved changes, by label: closing one asks first.
    dirty: Mutex<std::collections::HashSet<String>>,
    /// The file each window shows, by label, for those with one.
    paths: Mutex<HashMap<String, String>>,
    math_cache: Mutex<HashMap<(String, bool), Result<String, String>>>,
    /// Files for windows to open once their frontend asks, by label: the
    /// file the app was launched with, or one sent to a new window.
    pending_open: Mutex<HashMap<String, String>>,
    /// Which settings the menu shows checked (see `menu::SETTINGS`).
    checked: Mutex<HashMap<String, bool>>,
    /// Recently opened documents, as File > Open Recent lists them.
    recent: Mutex<Vec<String>>,
}

#[derive(Serialize)]
struct OpenedFile {
    path: String,
    text: String,
    /// When the file was last modified (see `files::modified_ms`).
    modified: Option<u64>,
}

/// The error a save gets when the file changed on disk since it was read.
const CHANGED_ON_DISK: &str = "rinee:changed-on-disk";

#[tauri::command]
fn read_file(path: String) -> Result<OpenedFile, String> {
    let text = files::read_document(Path::new(&path))?;
    let modified = files::modified_ms(Path::new(&path));
    Ok(OpenedFile { path, text, modified })
}

#[tauri::command]
fn write_file(path: String, text: String, expected_modified: Option<u64>) -> Result<Option<u64>, String> {
    let path = Path::new(&path);
    // Someone else changed the file since we read or wrote it: don't
    // overwrite their work unless asked again without `expected_modified`.
    if let Some(expected) = expected_modified
        && files::modified_ms(path).is_some_and(|m| m != expected)
    {
        return Err(CHANGED_ON_DISK.to_owned());
    }
    // The editor works in `\n`; a file that ended its lines in `\r\n` keeps
    // doing so.
    let mut text = if files::uses_crlf(path) { text.replace("\r\n", "\n").replace('\n', "\r\n") } else { text };
    // So does one that began with a UTF-8 byte order mark.
    if files::starts_with_bom(path) && !text.starts_with('\u{feff}') {
        text.insert(0, '\u{feff}');
    }
    files::write_atomic(path, text.as_bytes())?;
    Ok(files::modified_ms(path))
}

/// When a file was last modified, if it exists.
/// The clipboard's text, for Paste as Plain Text: the webview can only
/// read the clipboard in a paste event, which brings its formatting.
#[tauri::command]
fn clipboard_text<R: Runtime>(app: tauri::AppHandle<R>) -> Result<String, String> {
    use tauri_plugin_clipboard_manager::ClipboardExt;
    app.clipboard().read_text().map_err(|e| e.to_string())
}

/// Puts formatted text on the clipboard, with plain text for apps that
/// take only that: Copy as Rich Text, which the webview can only do in a
/// user gesture.
#[tauri::command]
fn write_clipboard_html<R: Runtime>(app: tauri::AppHandle<R>, html: String, text: String) -> Result<(), String> {
    use tauri_plugin_clipboard_manager::ClipboardExt;
    app.clipboard().write_html(html, Some(text)).map_err(|e| e.to_string())
}

/// Puts plain text on the clipboard: Copy as HTML Code, outside a user
/// gesture.
#[tauri::command]
fn write_clipboard_text<R: Runtime>(app: tauri::AppHandle<R>, text: String) -> Result<(), String> {
    use tauri_plugin_clipboard_manager::ClipboardExt;
    app.clipboard().write_text(text).map_err(|e| e.to_string())
}

#[derive(Serialize, Default)]
struct Folder {
    folders: Vec<String>,
    documents: Vec<String>,
}

/// The lines holding `query` in the documents under `dir`, for Find in
/// Folder.
#[tauri::command]
async fn search_folder(dir: String, query: String) -> Vec<search::Hit> {
    let hits = tauri::async_runtime::spawn_blocking(move || search::search(Path::new(&dir), &query));
    hits.await.unwrap_or_default()
}

/// The documents in `dir` and below it, for Quick Open.
#[tauri::command]
async fn documents_under(dir: String) -> Vec<String> {
    let docs = tauri::async_runtime::spawn_blocking(move || files::documents_under(Path::new(&dir), 5000));
    docs.await.unwrap_or_default().into_iter().map(|p| p.to_string_lossy().into_owned()).collect()
}

/// The pictures under `dir`, nearer ones first, for an image's address.
#[tauri::command]
async fn images_under(dir: String) -> Vec<String> {
    let found = tauri::async_runtime::spawn_blocking(move || files::images_under(Path::new(&dir), 5000));
    found.await.unwrap_or_default().into_iter().map(|p| p.to_string_lossy().into_owned()).collect()
}

/// The folders and documents in `dir`, for the Files panel.
#[tauri::command]
async fn list_folder(dir: String) -> Folder {
    let entries = tauri::async_runtime::spawn_blocking(move || files::folder_entries(Path::new(&dir)));
    let (folders, documents) = entries.await.unwrap_or_default();
    let strings = |l: Vec<PathBuf>| l.into_iter().map(|p| p.to_string_lossy().into_owned()).collect();
    Folder { folders: strings(folders), documents: strings(documents) }
}

/// Gives the windows a light or dark look (title bars and panels
/// included); `None` follows the system.
#[tauri::command]
fn set_theme<R: Runtime>(app: tauri::AppHandle<R>, theme: Option<String>) {
    // Remembered for the next launch's windows; failing that, they only
    // take it once their page has loaded.
    if let Ok(dir) = data_dir(&app) {
        let _ = theme::save(&dir, theme.as_deref());
    }
    app.set_theme(theme::parse(theme.as_deref()));
}

#[tauri::command]
fn file_modified(path: String) -> Option<u64> {
    files::modified_ms(Path::new(&path))
}

/// Shows the file at `path` selected in Finder, or the system's file
/// manager.
#[tauri::command]
fn show_in_folder(path: String) -> Result<(), String> {
    tauri_plugin_opener::reveal_item_in_dir(&path).map_err(|e| format!("Cannot show {path}: {e}"))
}

/// Exports to PDF; returns the warnings, or the errors on failure.
#[tauri::command]
async fn export_pdf(markdown: String, doc_path: Option<String>, out_path: String) -> Result<Vec<String>, Vec<String>> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = files::document_root(doc_path.as_deref());
        let pdf = COMPILER
            .markdown_to_pdf(&markdown, &root)
            .map_err(|errs| errs.iter().map(ToString::to_string).collect::<Vec<_>>())?;
        files::write_atomic(Path::new(&out_path), &pdf.bytes).map_err(|e| vec![e])?;
        Ok(pdf.warnings.iter().map(ToString::to_string).collect())
    })
    .await
    .map_err(|e| vec![e.to_string()])?
}

/// Writes the Typst source the PDF is made from.
#[tauri::command]
fn export_typst(markdown: String, out_path: String) -> Result<(), String> {
    let source = rinee_pdf::markdown_to_typst(&markdown);
    files::write_atomic(Path::new(&out_path), source.as_bytes())
}

/// Prints the document as its PDF; returns the warnings, or the errors
/// when it can't be made.
#[tauri::command]
async fn print_pdf<R: Runtime>(
    window: tauri::Window<R>,
    markdown: String,
    doc_path: Option<String>,
    title: String,
) -> Result<Vec<String>, Vec<String>> {
    let pdf = tauri::async_runtime::spawn_blocking(move || {
        let root = files::document_root(doc_path.as_deref());
        COMPILER
            .markdown_to_pdf(&markdown, &root)
            .map_err(|errs| errs.iter().map(ToString::to_string).collect::<Vec<_>>())
    })
    .await
    .map_err(|e| vec![e.to_string()])??;
    print::print(&window, pdf.bytes, title).map_err(|e| vec![e])?;
    Ok(pdf.warnings.iter().map(ToString::to_string).collect())
}

/// Writes the document as a Word file, its formulas as Word equations and
/// its images, found beside it, embedded.
#[tauri::command]
async fn export_docx(markdown: String, doc_path: Option<String>, out_path: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = files::document_root(doc_path.as_deref());
        let docx = COMPILER.markdown_to_docx(&markdown, &root);
        files::write_atomic(Path::new(&out_path), &docx)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Citations of `keys` (in the order the text cites them) and the
/// bibliography, as HTML, for an export other than PDF.
#[derive(Serialize)]
struct Citations {
    cites: HashMap<String, String>,
    entries: Vec<String>,
    /// Cited keys the bibliography has no entry for.
    missing: Vec<String>,
    /// Every key, with how its entry reads in short.
    available: Vec<(String, String)>,
}

#[tauri::command]
async fn format_citations(
    doc_path: Option<String>,
    bibliography: String,
    style: Option<String>,
    lang: String,
    keys: Vec<String>,
) -> Result<Citations, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = files::document_root(doc_path.as_deref());
        let c = rinee_pdf::format_citations(&root, &bibliography, style.as_deref(), &lang, &keys)?;
        Ok(Citations { cites: c.cites, entries: c.entries, missing: c.missing, available: c.available })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// A Mermaid diagram as SVG, drawn off the main thread (a panic in the
/// renderer comes back as an error).
/// The document as one tall PNG image, written to `out_path`; its
/// warnings, or why it failed.
#[tauri::command]
async fn export_png(markdown: String, doc_path: Option<String>, out_path: String) -> Result<Vec<String>, Vec<String>> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = files::document_root(doc_path.as_deref());
        let png = COMPILER
            .markdown_to_png(&markdown, &root)
            .map_err(|errs| errs.iter().map(ToString::to_string).collect::<Vec<_>>())?;
        files::write_atomic(Path::new(&out_path), &png.bytes).map_err(|e| vec![e])?;
        Ok(png.warnings.iter().map(ToString::to_string).collect())
    })
    .await
    .map_err(|e| vec![e.to_string()])?
}

#[tauri::command]
async fn render_diagram(code: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || rinee_core::diagram::svg(&code))
        .await
        .map_err(|_| "the diagram could not be drawn".to_owned())?
}

#[tauri::command]
async fn render_math(state: State<'_, AppState>, math: String, display: bool) -> Result<String, String> {
    let key = (math, display);
    if let Some(hit) = state.math_cache.lock().unwrap().get(&key) {
        return hit.clone();
    }
    let (math, display) = key.clone();
    let result = tauri::async_runtime::spawn_blocking(move || COMPILER.math_svg(&math, display).map(|m| m.svg))
        .await
        .map_err(|e| e.to_string())?;
    let mut cache = state.math_cache.lock().unwrap();
    if cache.len() >= MATH_CACHE_LIMIT {
        cache.clear();
    }
    cache.insert(key, result.clone());
    result
}

#[tauri::command]
async fn image_src(doc_path: Option<String>, url: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || files::image_src(doc_path.as_deref(), &url))
        .await
        .map_err(|e| e.to_string())?
}

/// Stores a pasted image next to the document; returns the path to link.
#[tauri::command]
async fn save_image(doc_path: String, name: String, data_url: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || files::save_image_data(&doc_path, &name, &data_url))
        .await
        .map_err(|e| e.to_string())?
}

/// Makes a dropped image file linkable from the document; returns the path.
#[tauri::command]
async fn import_image(doc_path: String, path: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || files::import_image(&doc_path, Path::new(&path)))
        .await
        .map_err(|e| e.to_string())?
}

/// Where the app keeps its own files, when not the platform's app data
/// folder (tests use a temporary one).
struct DataDir(PathBuf);

/// The folder for recovery copies and the recent documents list.
fn data_dir<R: Runtime>(app: &tauri::AppHandle<R>) -> Result<PathBuf, String> {
    match app.try_state::<DataDir>() {
        Some(dir) => Ok(dir.0.clone()),
        None => app.path().app_data_dir().map_err(|e| e.to_string()),
    }
}

/// The user's own stylesheet, `custom.css` in the app's data folder, laid
/// over rinee's look: empty when there is none (or it is over 1 MB).
#[tauri::command]
fn custom_css<R: Runtime>(app: tauri::AppHandle<R>) -> String {
    let Ok(path) = data_dir(&app).map(|d| d.join("custom.css")) else { return String::new() };
    match std::fs::metadata(&path) {
        Ok(m) if m.len() <= 1 << 20 => std::fs::read_to_string(path).unwrap_or_default(),
        _ => String::new(),
    }
}

/// What a new `custom.css` starts as.
const CUSTOM_CSS_STARTER: &str = "/* Your own look for rinee, laid over its styles: save, then return to
   a rinee window to see it. Some places to start: */

/* :root {
  --font-text: Georgia, serif;
  --accent: #b0413e;
} */

/* .editor { max-width: 52em; } */
";

/// `custom.css`, created with a starter when there is none (never written
/// over), for View › Appearance › Custom CSS to open.
fn ensure_custom_css(dir: &Path) -> Result<PathBuf, String> {
    let path = dir.join("custom.css");
    std::fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
        Ok(mut f) => {
            use std::io::Write;
            f.write_all(CUSTOM_CSS_STARTER.as_bytes()).map_err(|e| format!("Cannot write {}: {e}", path.display()))?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(format!("Cannot create {}: {e}", path.display())),
    }
    Ok(path)
}

/// Opens `custom.css` in the app that edits CSS, starting one if needed.
#[tauri::command]
fn open_custom_css<R: Runtime>(app: tauri::AppHandle<R>) -> Result<(), String> {
    let path = ensure_custom_css(&data_dir(&app)?)?;
    tauri_plugin_opener::open_path(&path, None::<&str>).map_err(|e| format!("Cannot open {}: {e}", path.display()))
}

/// Keeps a copy of unsaved work (see `recovery`).
#[tauri::command]
async fn save_recovery<R: Runtime>(
    app: tauri::AppHandle<R>,
    window: tauri::Window<R>,
    path: Option<String>,
    text: String,
) -> Result<(), String> {
    let dir = data_dir(&app)?;
    let label = window.label().to_owned();
    tauri::async_runtime::spawn_blocking(move || recovery::save(&dir, &label, &recovery::Recovery { path, text }))
        .await
        .map_err(|e| e.to_string())?
}

/// The copy of unsaved work left by a previous run, if any.
#[tauri::command]
fn take_recovery<R: Runtime>(app: tauri::AppHandle<R>, window: tauri::Window<R>) -> Option<recovery::Recovery> {
    recovery::load(&data_dir(&app).ok()?, window.label())
}

/// Creates an empty, untitled document in `dir`; returns its path.
#[tauri::command]
fn create_document(dir: String) -> Result<String, String> {
    files::create_document(Path::new(&dir)).map(|p| p.to_string_lossy().into_owned())
}

/// Renames this window's document to `name` in its folder, and follows
/// it in File › Open Recent; returns its new path.
#[tauri::command]
fn rename_document<R: Runtime>(
    app: tauri::AppHandle<R>,
    state: State<'_, AppState>,
    window: tauri::Window<R>,
    path: String,
    name: String,
) -> Result<String, String> {
    let to = rename_file(app, state.clone(), path, name)?;
    state.paths.lock().unwrap().insert(window.label().to_owned(), to.clone());
    Ok(to)
}

/// Renames the document at `path`, which no window shows, to `name` (as
/// `rename_document`); Open Recent follows it.
#[tauri::command]
fn rename_file<R: Runtime>(
    app: tauri::AppHandle<R>,
    state: State<'_, AppState>,
    path: String,
    name: String,
) -> Result<String, String> {
    let to = files::rename_document(Path::new(&path), &name)?.to_string_lossy().into_owned();
    let list = state.recent.lock().unwrap().clone();
    if list.contains(&path) {
        let list = list.into_iter().map(|p| if p == path { to.clone() } else { p }).collect();
        set_recent(&app, list)?;
    }
    Ok(to)
}

/// Puts a document at the top of File > Open Recent.
#[tauri::command]
fn add_recent<R: Runtime>(app: tauri::AppHandle<R>, state: State<'_, AppState>, path: String) -> Result<(), String> {
    let list = recent::add(state.recent.lock().unwrap().clone(), &path);
    set_recent(&app, list)
}

/// Replaces the recent documents list: in memory, on disk and in the menu.
fn set_recent<R: Runtime>(app: &tauri::AppHandle<R>, list: Vec<String>) -> Result<(), String> {
    *app.state::<AppState>().recent.lock().unwrap() = list.clone();
    recent::save(&data_dir(app)?, &list)?;
    rebuild_menu(app)
}

/// A setting a window changed, for the other windows to follow.
#[derive(Clone, serde::Serialize)]
struct Setting {
    id: String,
    checked: bool,
}

/// Shows a setting the frontend keeps, such as spell checking, as checked
/// or not in the menu. Settings are the app's: when one changes, the other
/// windows are told.
#[tauri::command]
fn set_menu_checked<R: Runtime>(
    app: tauri::AppHandle<R>,
    window: tauri::Window<R>,
    id: String,
    checked: bool,
) -> Result<(), String> {
    let changed = app.state::<AppState>().checked.lock().unwrap().insert(id.clone(), checked) != Some(checked);
    if !changed {
        return Ok(());
    }
    for label in app.webview_windows().into_keys().filter(|l| l != window.label()) {
        let _ = app.emit_to(&label, "setting", Setting { id: id.clone(), checked });
    }
    rebuild_menu(&app)
}

/// Builds the menu again from the app's state.
fn rebuild_menu<R: Runtime>(app: &tauri::AppHandle<R>) -> Result<(), String> {
    // Menus can only be built on the main thread; commands and menu
    // events may run elsewhere.
    if app.menu().is_some() {
        let handle = app.clone();
        app.run_on_main_thread(move || {
            let state = handle.state::<AppState>();
            let recent = state.recent.lock().unwrap().clone();
            let checked = state.checked.lock().unwrap().clone();
            if let Ok(menu) = menu::build(&handle, &recent, &checked) {
                let _ = menu::install(&handle, menu);
            }
        })
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The window menu commands act on: the focused one, or any.
fn active_window<R: Runtime>(app: &tauri::AppHandle<R>) -> Option<String> {
    let windows = app.webview_windows();
    let focused = windows.iter().find(|(_, w)| w.is_focused().unwrap_or(false));
    focused.or_else(|| windows.iter().next()).map(|(label, _)| label.clone())
}

/// Opens another window, with an empty document or the file at `path`;
/// returns its label.
fn new_window<R: Runtime>(app: &tauri::AppHandle<R>, path: Option<String>) -> Result<String, String> {
    let windows = app.webview_windows();
    let label = (2..).map(|n| format!("doc-{n}")).find(|l| !windows.contains_key(l)).unwrap_or_default();
    if let Some(path) = path {
        app.state::<AppState>().pending_open.lock().unwrap().insert(label.clone(), path);
    }
    open_window(app, &label)?;
    Ok(label)
}

/// Opens a document window labelled `label`.
fn open_window<R: Runtime>(app: &tauri::AppHandle<R>, label: &str) -> Result<(), String> {
    let windows = app.webview_windows();
    let mut builder = tauri::WebviewWindowBuilder::new(app, label, tauri::WebviewUrl::default())
        .title("rinee")
        .inner_size(1000.0, 820.0)
        .min_inner_size(480.0, 360.0);
    if let Some((x, y, width, height)) = active_window(app).and_then(|l| windows.get(&l).and_then(cascade)) {
        builder = builder.position(x, y).inner_size(width, height);
    }
    builder.build().map_err(|e| e.to_string())?;
    Ok(())
}

/// Where a window opened from `from` goes, in logical units: the same size,
/// a step down and to the right, or back at the top left of the screen when
/// that step would run off its right side or take the title bar more than a
/// third of the way down. (Windows may hang off the bottom, as tall ones do.)
fn cascade<R: Runtime>(from: &tauri::WebviewWindow<R>) -> Option<(f64, f64, f64, f64)> {
    const STEP: f64 = 28.0;
    let scale = from.scale_factor().ok()?;
    let at = from.outer_position().ok()?.to_logical::<f64>(scale);
    let outer = from.outer_size().ok()?.to_logical::<f64>(scale);
    let inner = from.inner_size().ok()?.to_logical::<f64>(scale);
    let (mut x, mut y) = (at.x + STEP, at.y + STEP);
    if let Some(screen) = from.current_monitor().ok().flatten() {
        let area = screen.work_area();
        let origin = area.position.to_logical::<f64>(scale);
        let size = area.size.to_logical::<f64>(scale);
        if x + outer.width > origin.x + size.width || y > origin.y + size.height / 3.0 {
            (x, y) = (origin.x + STEP, origin.y + STEP);
        }
    }
    Some((x, y, inner.width, inner.height))
}

/// Menu items that the app handles itself rather than the frontend; the
/// rest go to the active window.
fn on_menu<R: Runtime>(app: &tauri::AppHandle<R>, id: &str) {
    let state = app.state::<AppState>();
    let Some(window) = active_window(app) else { return };
    if let Some(i) = id.strip_prefix(menu::RECENT).and_then(|i| i.parse::<usize>().ok()) {
        let path = state.recent.lock().unwrap().get(i).cloned();
        if let Some(path) = path {
            let _ = app.emit_to(&window, "open-file", path);
        }
    } else if let Some(path) = id.strip_prefix(menu::OPEN_IN_WINDOW) {
        // One already open comes forward instead.
        if bring_forward(app, path).is_none() {
            let _ = new_window(app, Some(path.to_owned()));
        }
    } else if let Some(path) = id.strip_prefix(menu::RENAME) {
        // The window showing it renames it, as its File › Rename… does.
        match bring_forward(app, path) {
            Some(label) => {
                let _ = app.emit_to(&label, "menu", "rename");
            }
            None => {
                let _ = app.emit_to(&window, "menu", id);
            }
        }
    } else if let Some(path) = id.strip_prefix(menu::REVEAL) {
        let _ = show_in_folder(path.to_owned());
    } else if id == menu::CLEAR_RECENT {
        let _ = set_recent(app, Vec::new());
    } else if id == menu::NEW_WINDOW {
        let _ = new_window(app, None);
    } else if id == menu::QUIT {
        for label in app.webview_windows().keys() {
            let _ = app.emit_to(label, "menu", id);
        }
    } else {
        let _ = app.emit_to(&window, "menu", id);
    }
}

#[tauri::command]
fn clear_recovery<R: Runtime>(app: tauri::AppHandle<R>, window: tauri::Window<R>) {
    if let Ok(dir) = data_dir(&app) {
        recovery::clear(&dir, window.label());
    }
}

/// What the window shows: whether it has unsaved changes, and its file.
#[tauri::command]
fn set_document<R: Runtime>(state: State<'_, AppState>, window: tauri::Window<R>, dirty: bool, path: Option<String>) {
    let label = window.label().to_owned();
    let mut set = state.dirty.lock().unwrap();
    if dirty {
        set.insert(label.clone());
    } else {
        set.remove(&label);
    }
    let mut paths = state.paths.lock().unwrap();
    match path {
        Some(path) => paths.insert(label, path),
        None => paths.remove(&label),
    };
}

/// Brings forward the window showing the file at `path`; false if none does.
#[tauri::command]
fn show_document<R: Runtime>(app: tauri::AppHandle<R>, path: String) -> bool {
    bring_forward(&app, &path).is_some()
}

/// As `show_document`.
fn bring_forward<R: Runtime>(app: &tauri::AppHandle<R>, path: &str) -> Option<String> {
    let canonical = |p: &str| std::fs::canonicalize(p).ok();
    let same = |p: &str| p == path || canonical(p).is_some_and(|c| Some(c) == canonical(path));
    let label = app.state::<AppState>().paths.lock().unwrap().iter().find(|(_, p)| same(p)).map(|(l, _)| l.clone())?;
    let window = app.get_webview_window(&label)?;
    let _ = window.unminimize();
    window.set_focus().is_ok().then_some(label)
}

/// Shows the Files panel's menu for the document (or folder) at `path`
/// where the pointer is.
#[tauri::command]
fn file_menu<R: Runtime>(
    app: tauri::AppHandle<R>,
    window: tauri::Window<R>,
    path: String,
    document: bool,
) -> Result<(), String> {
    let menu = menu::file_menu(&app, &path, document).map_err(|e| e.to_string())?;
    window.popup_menu(&menu).map_err(|e| e.to_string())
}

#[tauri::command]
fn set_title<R: Runtime>(window: tauri::Window<R>, title: String) -> Result<(), String> {
    window.set_title(&title).map_err(|e| e.to_string())
}

/// Closes the window, assuming the frontend already resolved unsaved changes.
#[tauri::command]
fn close_window<R: Runtime>(state: State<'_, AppState>, window: tauri::Window<R>) -> Result<(), String> {
    state.dirty.lock().unwrap().remove(window.label());
    state.paths.lock().unwrap().remove(window.label());
    window.close().map_err(|e| e.to_string())
}

/// The file this window should open first, if any (taken once).
#[tauri::command]
fn take_pending_open<R: Runtime>(state: State<'_, AppState>, window: tauri::Window<R>) -> Option<String> {
    state.pending_open.lock().unwrap().remove(window.label())
}

/// Opens the file at `path` in a window of its own, for a window that is
/// already in use.
#[tauri::command]
fn open_in_new_window<R: Runtime>(app: tauri::AppHandle<R>, path: String) -> Result<(), String> {
    new_window(&app, Some(path)).map(drop)
}

/// Files from the system ("Open With", a double click): the active window
/// gets the first, and opens it itself or in a new window; the others get a
/// window each.
#[cfg_attr(not(any(target_os = "macos", target_os = "ios")), allow(dead_code))]
fn open_files<R: Runtime>(app: &tauri::AppHandle<R>, paths: Vec<String>) {
    let mut paths = paths.into_iter();
    if let Some(first) = paths.next() {
        let window = active_window(app).unwrap_or_else(|| "main".to_owned());
        // Kept for the frontend in case it has not started listening yet.
        app.state::<AppState>().pending_open.lock().unwrap().insert(window.clone(), first.clone());
        let _ = app.emit_to(&window, "open-file", first);
    }
    for path in paths {
        let _ = new_window(app, Some(path));
    }
}

/// The commands the frontend can call.
fn handlers<R: Runtime>() -> impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        drop::drop_info,
        file_menu,
        rename_file,
        read_file,
        set_menu_checked,
        write_file,
        file_modified,
        set_theme,
        list_folder,
        documents_under,
        search_folder,
        rename_document,
        create_document,
        show_in_folder,
        print_pdf,
        export_typst,
        clipboard_text,
        write_clipboard_html,
        write_clipboard_text,
        export_pdf,
        export_docx,
        export_png,
        format_citations,
        render_math,
        render_diagram,
        images_under,
        image_src,
        save_image,
        import_image,
        save_recovery,
        custom_css,
        open_custom_css,
        take_recovery,
        clear_recovery,
        set_document,
        show_document,
        set_title,
        close_window,
        take_pending_open,
        open_in_new_window,
        add_recent,
    ]
}

fn launch_file() -> Option<String> {
    std::env::args()
        .skip(1)
        .filter(|a| !a.starts_with('-'))
        .map(PathBuf::from)
        .find(|p| p.is_file())
        .and_then(|p| std::fs::canonicalize(&p).ok().or(Some(p)))
        .map(|p| p.to_string_lossy().into_owned())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let pending = launch_file().map(|p| ("main".to_owned(), p)).into_iter().collect();
    let state = AppState { pending_open: Mutex::new(pending), ..AppState::default() };
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        // Reopen the window where and as large as it was.
        // Only the first window comes back where it was; the others cascade
        // from whichever window opened them.
        .plugin(tauri_plugin_window_state::Builder::default().with_filter(|label| label == "main").build())
        .manage(state)
        .setup(|app| {
            std::thread::spawn(|| LazyLock::force(&COMPILER));
            let dir = data_dir(app.handle());
            if let Some(look) = dir.as_ref().ok().and_then(|d| theme::load(d)) {
                app.set_theme(Some(look));
            }
            let recent = dir.as_ref().map(|d| recent::load(d)).unwrap_or_default();
            menu::install(app.handle(), menu::build(app.handle(), &recent, &HashMap::new())?)?;
            *app.state::<AppState>().recent.lock().unwrap() = recent;
            // Windows that closed with unsaved work, in a crash or a forced
            // quit, come back to offer it.
            for label in dir.map(|d| recovery::others(&d)).unwrap_or_default() {
                let _ = open_window(app.handle(), &label);
            }
            Ok(())
        })
        .on_menu_event(|app, event| on_menu(app, event.id().0.as_str()))
        .on_window_event(|window, event| match event {
            WindowEvent::CloseRequested { api, .. } => {
                let dirty = window.state::<AppState>().dirty.lock().unwrap().contains(window.label());
                if dirty {
                    api.prevent_close();
                    let _ = window.emit_to(window.label(), "close-requested", ());
                }
            }
            // A later window may take the same label.
            WindowEvent::Destroyed => {
                let state = window.state::<AppState>();
                state.pending_open.lock().unwrap().remove(window.label());
                state.dirty.lock().unwrap().remove(window.label());
                state.paths.lock().unwrap().remove(window.label());
            }
            _ => {}
        })
        .invoke_handler(handlers())
        .build(tauri::generate_context!())
        .expect("error while building rinee");

    app.run(|app, event| {
        // macOS delivers "Open With" and double-clicked files here.
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        if let tauri::RunEvent::Opened { urls } = &event {
            let paths = urls.iter().filter_map(|u| u.to_file_path().ok());
            open_files(app, paths.map(|p| p.to_string_lossy().into_owned()).collect());
        }
        let _ = (app, &event);
    });
}
