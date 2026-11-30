//! Calls the commands the way the frontend does: JSON payloads with
//! camelCase keys through the IPC layer, on Tauri's mock runtime.

use serde_json::{Value, json};
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder, mock_context, noop_assets};
use tauri::webview::InvokeRequest;
use tauri::{Listener, Manager, WebviewWindow, WebviewWindowBuilder};

use crate::{AppState, DataDir, handlers};

fn app() -> (tauri::App<MockRuntime>, WebviewWindow<MockRuntime>) {
    app_in(temp_dir("data"))
}

/// An app keeping its own files in `data`.
fn app_in(data: std::path::PathBuf) -> (tauri::App<MockRuntime>, WebviewWindow<MockRuntime>) {
    let app = mock_builder()
        .manage(AppState::default())
        .manage(DataDir(data))
        .invoke_handler(handlers())
        .build(mock_context(noop_assets()))
        .expect("mock app");
    let window = WebviewWindowBuilder::new(&app, "main", Default::default()).build().expect("window");
    (app, window)
}

fn call(window: &WebviewWindow<MockRuntime>, cmd: &str, args: Value) -> Result<Value, Value> {
    let request = InvokeRequest {
        cmd: cmd.into(),
        callback: CallbackFn(0),
        error: CallbackFn(1),
        // The app's own origin, where app commands are allowed.
        url: if cfg!(windows) { "http://tauri.localhost" } else { "tauri://localhost" }.parse().unwrap(),
        body: InvokeBody::Json(args),
        headers: Default::default(),
        invoke_key: INVOKE_KEY.to_string(),
    };
    get_ipc_response(window, request).map(|b| b.deserialize::<Value>().unwrap())
}

fn temp_dir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("rinee-ipc-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn files_round_trip() {
    let (_app, w) = app();
    let dir = temp_dir("files");
    let path = dir.join("doc.md").to_string_lossy().into_owned();
    let written = call(&w, "write_file", json!({ "path": path, "text": "# Hi\r\n" })).unwrap();
    let modified = written.as_u64().expect("modification time");
    let opened = call(&w, "read_file", json!({ "path": path })).unwrap();
    assert_eq!(opened, json!({ "path": path, "text": "# Hi\n", "modified": modified }));
    assert_eq!(call(&w, "file_modified", json!({ "path": path })).unwrap(), json!(modified));
    assert!(call(&w, "read_file", json!({ "path": dir.join("missing.md") })).is_err());
    assert_eq!(call(&w, "file_modified", json!({ "path": dir.join("missing.md") })).unwrap(), Value::Null);
    // A file with Windows line endings keeps them when saved; others get `\n`.
    let win = dir.join("win.md");
    std::fs::write(&win, "# Hi\r\n\r\nold\r\n").unwrap();
    call(&w, "write_file", json!({ "path": win, "text": "# Hi\n\nnew\n" })).unwrap();
    assert_eq!(std::fs::read_to_string(&win).unwrap(), "# Hi\r\n\r\nnew\r\n");
    let bom = dir.join("bom.md");
    std::fs::write(&bom, "\u{feff}# Hi\n").unwrap();
    assert_eq!(call(&w, "read_file", json!({ "path": bom })).unwrap()["text"], "# Hi\n");
    call(&w, "write_file", json!({ "path": bom, "text": "# Hi\n\nnew\n" })).unwrap();
    assert_eq!(std::fs::read_to_string(&bom).unwrap(), "\u{feff}# Hi\n\nnew\n");
    let unix = dir.join("unix.md");
    std::fs::write(&unix, "# Hi\n").unwrap();
    call(&w, "write_file", json!({ "path": unix, "text": "# Hi\n\nnew\n" })).unwrap();
    assert_eq!(std::fs::read_to_string(&unix).unwrap(), "# Hi\n\nnew\n");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn saving_over_changes_made_elsewhere_needs_confirmation() {
    let (_app, w) = app();
    let dir = temp_dir("conflict");
    let path = dir.join("doc.md").to_string_lossy().into_owned();
    let ours = call(&w, "write_file", json!({ "path": path, "text": "ours" })).unwrap();
    // Another program saves later.
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&path, "theirs").unwrap();
    let refused = call(&w, "write_file", json!({ "path": path, "text": "ours 2", "expectedModified": ours }));
    assert_eq!(refused, Err(json!("rinee:changed-on-disk")));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "theirs");
    call(&w, "write_file", json!({ "path": path, "text": "ours 2" })).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "ours 2");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn images() {
    let (_app, w) = app();
    let dir = temp_dir("img");
    std::fs::write(dir.join("a.svg"), "<svg/>").unwrap();
    let doc = dir.join("doc.md").to_string_lossy().into_owned();
    let src = call(&w, "image_src", json!({ "docPath": doc, "url": "a.svg" })).unwrap();
    assert!(src.as_str().unwrap().starts_with("data:image/svg+xml;base64,"));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn pasted_and_dropped_images() {
    let (_app, w) = app();
    let dir = temp_dir("assets");
    let doc = dir.join("doc.md").to_string_lossy().into_owned();
    let pasted = call(
        &w,
        "save_image",
        json!({ "docPath": doc, "name": "image.png", "dataUrl": "data:image/png;base64,iVBORw0K" }),
    );
    assert_eq!(pasted.unwrap(), json!("assets/image.png"));
    let src = dir.join("figure.gif");
    std::fs::write(&src, b"GIF89a").unwrap();
    let dropped = call(&w, "import_image", json!({ "docPath": doc, "path": src }));
    assert_eq!(dropped.unwrap(), json!("figure.gif"));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn export_typst_writes_the_source() {
    let (_app, w) = app();
    let dir = temp_dir("typ");
    let out = dir.join("out.typ");
    call(&w, "export_typst", json!({ "markdown": "# Title\r\n\nH~2~O and $x$.", "outPath": out })).unwrap();
    let source = std::fs::read_to_string(&out).unwrap();
    assert!(source.contains("= Title") && source.contains("H#sub[2];O and $x$."), "{source}");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn export_pdf_writes_a_file() {
    let (_app, w) = app();
    let dir = temp_dir("pdf");
    let out = dir.join("out.pdf").to_string_lossy().into_owned();
    let warnings =
        call(&w, "export_pdf", json!({ "markdown": "# Title\n\nHello $x$.", "docPath": null, "outPath": out }))
            .unwrap();
    assert_eq!(warnings, json!([]));
    assert!(std::fs::read(&out).unwrap().starts_with(b"%PDF"));
    let missing = dir.join("no/such/dir/out.pdf").to_string_lossy().into_owned();
    assert!(call(&w, "export_pdf", json!({ "markdown": "x", "docPath": null, "outPath": missing })).is_err());
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn export_pdf_draws_the_images_beside_the_document() {
    let (_app, w) = app();
    let dir = temp_dir("pdf-image");
    // A 1 × 1 gray PNG.
    let png = b"\x89PNG\x0d\x0a\x1a\x0a\x00\x00\x00\x0dIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x00\x00\x00\x00\x3a\x7e\x9bU\x00\x00\x00\x0aIDATx\x9cch\x00\x00\x00\x82\x00\x81w\xcdr\xb6\x00\x00\x00\x00IEND\xaeB\x60\x82";
    std::fs::write(dir.join("dot.png"), png).unwrap();
    let doc = dir.join("doc.md").to_string_lossy().into_owned();
    let out = dir.join("out.pdf").to_string_lossy().into_owned();
    call(&w, "export_pdf", json!({ "markdown": "![Dot](dot.png)\n", "docPath": doc, "outPath": out })).unwrap();
    let pdf = String::from_utf8_lossy(&std::fs::read(&out).unwrap()).into_owned();
    assert!(pdf.contains("/Subtype /Image /Width 1 /Height 1"), "the image is drawn");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn export_pdf_sets_the_font_beside_the_document_or_fails() {
    let (_app, w) = app();
    let dir = temp_dir("pdf-font");
    std::fs::create_dir_all(dir.join("fonts")).unwrap();
    std::fs::write(dir.join("fonts/mono.ttf"), include_bytes!("../../rinpdf/fonts/NotoSansMono-Regular.ttf")).unwrap();
    let doc = dir.join("doc.md").to_string_lossy().into_owned();
    let out = dir.join("out.pdf").to_string_lossy().into_owned();
    let export =
        |markdown: &str| call(&w, "export_pdf", json!({ "markdown": markdown, "docPath": doc, "outPath": out }));
    export("---\nfont: Noto Sans Mono\n---\nHi\n").unwrap();
    let pdf = String::from_utf8_lossy(&std::fs::read(&out).unwrap()).into_owned();
    assert!(pdf.contains("+NotoSansMono-Regular") && !pdf.contains("STIXTwoText-Regular"));
    std::fs::remove_file(&out).unwrap();
    let err = export("---\nfont: Noto Sans Mono\n---\n# Bold\n").unwrap_err();
    assert!(err.to_string().contains("has no bold face"), "{err}");
    assert!(!std::path::Path::new(&out).exists(), "no PDF");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn export_docx_writes_a_file() {
    let (_app, w) = app();
    let dir = temp_dir("docx");
    let out = dir.join("out.docx").to_string_lossy().into_owned();
    call(&w, "export_docx", json!({ "markdown": "# Title\n\nHello.", "docPath": null, "outPath": out })).unwrap();
    assert!(std::fs::read(&out).unwrap().starts_with(b"PK\x03\x04"));
    let missing = dir.join("no/such/dir/out.docx").to_string_lossy().into_owned();
    assert!(call(&w, "export_docx", json!({ "markdown": "x", "docPath": null, "outPath": missing })).is_err());
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn dirty_flag_and_pending_open() {
    let (app, w) = app();
    call(&w, "set_document", json!({ "dirty": true })).unwrap();
    // Each window has its own unsaved changes.
    let other = WebviewWindowBuilder::new(&app, "w2", Default::default()).build().expect("window");
    let dirty = || app.state::<AppState>().dirty.lock().unwrap().clone();
    assert_eq!(dirty(), ["main".to_owned()].into());
    call(&other, "set_document", json!({ "dirty": true, "path": "/d/a.md" })).unwrap();
    call(&w, "set_document", json!({ "dirty": false })).unwrap();
    assert_eq!(dirty(), ["w2".to_owned()].into());
    // A file already showing in a window brings that window forward.
    assert_eq!(call(&w, "show_document", json!({ "path": "/d/a.md" })).unwrap(), json!(true));
    assert_eq!(call(&w, "show_document", json!({ "path": "/d/b.md" })).unwrap(), json!(false));
    call(&other, "set_document", json!({ "dirty": true, "path": null })).unwrap();
    assert_eq!(call(&w, "show_document", json!({ "path": "/d/a.md" })).unwrap(), json!(false));
    assert_eq!(call(&w, "take_pending_open", json!({})).unwrap(), Value::Null);
    call(&w, "set_title", json!({ "title": "doc.md — rinee" })).unwrap();
}

#[test]
fn files_go_to_the_window_that_opens_them() {
    let (app, w) = app();
    // A window in use asks for a new one, which takes the file when ready.
    call(&w, "open_in_new_window", json!({ "path": "/d/a.md" })).unwrap();
    let a = app.get_webview_window("doc-2").expect("new window");
    assert_eq!(call(&w, "take_pending_open", json!({})).unwrap(), Value::Null);
    assert_eq!(call(&a, "take_pending_open", json!({})).unwrap(), json!("/d/a.md"));
    assert_eq!(call(&a, "take_pending_open", json!({})).unwrap(), Value::Null);

    // From the system, the active window gets the first file (also kept
    // for it, in case it is still starting) and the rest get new windows.
    let (tx, rx) = std::sync::mpsc::channel();
    for window in [&w, &a] {
        let (tx, label) = (tx.clone(), window.label().to_owned());
        window.listen("open-file", move |e| tx.send((label.clone(), e.payload().to_owned())).unwrap());
    }
    crate::open_files(app.handle(), vec!["/d/b.md".into(), "/d/c.md".into()]);
    let got: Vec<(String, String)> = rx.try_iter().collect();
    assert_eq!(got.len(), 1);
    let (label, payload) = &got[0];
    assert_eq!(payload, "\"/d/b.md\"");
    let first = app.get_webview_window(label).unwrap();
    assert_eq!(call(&first, "take_pending_open", json!({})).unwrap(), json!("/d/b.md"));
    let c = app.get_webview_window("doc-3").expect("a window for the second file");
    assert_eq!(call(&c, "take_pending_open", json!({})).unwrap(), json!("/d/c.md"));
}

#[test]
fn recovery_round_trip() {
    let dir = temp_dir("recovery");
    let (_app, w) = app_in(dir.clone());
    assert_eq!(call(&w, "take_recovery", json!({})).unwrap(), Value::Null);
    call(&w, "save_recovery", json!({ "path": "/d/a.md", "text": "unsaved" })).unwrap();
    assert_eq!(call(&w, "take_recovery", json!({})).unwrap(), json!({ "path": "/d/a.md", "text": "unsaved" }));
    call(&w, "clear_recovery", json!({})).unwrap();
    assert_eq!(call(&w, "take_recovery", json!({})).unwrap(), Value::Null);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn custom_stylesheet() {
    let dir = temp_dir("css");
    let (_app, w) = app_in(dir.clone());
    assert_eq!(call(&w, "custom_css", json!({})).unwrap(), "");
    std::fs::write(dir.join("custom.css"), ".editor { color: teal }").unwrap();
    assert_eq!(call(&w, "custom_css", json!({})).unwrap(), ".editor { color: teal }");
    // A starter is written only where there is none.
    assert_eq!(crate::ensure_custom_css(&dir).unwrap(), dir.join("custom.css"));
    assert_eq!(std::fs::read_to_string(dir.join("custom.css")).unwrap(), ".editor { color: teal }");
    let fresh = dir.join("fresh");
    let made = crate::ensure_custom_css(&fresh).unwrap();
    assert!(std::fs::read_to_string(made).unwrap().starts_with("/* Your own look"));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn recent_documents() {
    let dir = temp_dir("recent");
    let (app, w) = app_in(dir.clone());
    for path in ["/w/report/notes.md", "/w/plan/notes.md", "/w/report/notes.md"] {
        call(&w, "add_recent", json!({ "path": path })).unwrap();
    }
    let saved: Vec<String> = serde_json::from_slice(&std::fs::read(dir.join("recent.json")).unwrap()).unwrap();
    assert_eq!(saved, ["/w/report/notes.md", "/w/plan/notes.md"]);
    let listed = app.state::<AppState>().recent.lock().unwrap().clone();
    assert_eq!(listed, saved);

    // Choosing one asks the window to open it.
    let (tx, rx) = std::sync::mpsc::channel();
    w.listen("open-file", move |e| tx.send(e.payload().to_owned()).unwrap());
    crate::on_menu(app.handle(), "recent:1");
    assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(1)).unwrap(), "\"/w/plan/notes.md\"");

    // New Window opens another; Quit goes to every window.
    crate::on_menu(app.handle(), "new_window");
    let other = app.get_webview_window("doc-2").expect("new window");
    let (tx, rx) = std::sync::mpsc::channel();
    for window in [&w, &other] {
        let (tx, label) = (tx.clone(), window.label().to_owned());
        window.listen("menu", move |e| tx.send((label.clone(), e.payload().to_owned())).unwrap());
    }
    crate::on_menu(app.handle(), "quit");
    let mut got: Vec<(String, String)> = rx.try_iter().collect();
    got.sort();
    assert_eq!(got, [("doc-2".to_owned(), "\"quit\"".to_owned()), ("main".to_owned(), "\"quit\"".to_owned())]);

    crate::on_menu(app.handle(), "clear_recent");
    assert!(app.state::<AppState>().recent.lock().unwrap().is_empty());
    assert_eq!(std::fs::read_to_string(dir.join("recent.json")).unwrap(), "[]");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn menu_settings_are_remembered_for_rebuilds() {
    let dir = temp_dir("checked");
    let (app, w) = app_in(dir.clone());
    call(&w, "set_menu_checked", json!({ "id": "toggle_spellcheck", "checked": false })).unwrap();
    let checked = app.state::<AppState>().checked.lock().unwrap().clone();
    assert_eq!(checked.get("toggle_spellcheck"), Some(&false));

    // A change reaches the other windows, once.
    let other = WebviewWindowBuilder::new(&app, "doc-2", Default::default()).build().expect("window");
    let (tx, rx) = std::sync::mpsc::channel();
    for window in [&w, &other] {
        let (tx, label) = (tx.clone(), window.label().to_owned());
        window.listen("setting", move |e| tx.send((label.clone(), e.payload().to_owned())).unwrap());
    }
    call(&w, "set_menu_checked", json!({ "id": "toggle_focus_mode", "checked": true })).unwrap();
    call(&other, "set_menu_checked", json!({ "id": "toggle_focus_mode", "checked": true })).unwrap();
    let got: Vec<(String, String)> = rx.try_iter().collect();
    assert_eq!(got, [("doc-2".to_owned(), r#"{"id":"toggle_focus_mode","checked":true}"#.to_owned())]);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn renaming_follows_the_document() {
    let data = temp_dir("rename-data");
    let (app, w) = app_in(data.clone());
    let dir = temp_dir("rename");
    let path = dir.join("draft.md").to_string_lossy().into_owned();
    std::fs::write(&path, "x").unwrap();
    call(&w, "add_recent", json!({ "path": path })).unwrap();
    call(&w, "add_recent", json!({ "path": "/w/other.md" })).unwrap();
    call(&w, "set_document", json!({ "dirty": false, "path": path })).unwrap();
    let renamed = call(&w, "rename_document", json!({ "path": path, "name": "final" })).unwrap();
    let to = dir.join("final.md").to_string_lossy().into_owned();
    assert_eq!(renamed, json!(to));
    assert_eq!(*app.state::<AppState>().recent.lock().unwrap(), ["/w/other.md", to.as_str()]);
    assert_eq!(app.state::<AppState>().paths.lock().unwrap().get("main"), Some(&to));
    assert!(call(&w, "rename_document", json!({ "path": to, "name": "a/b" })).is_err());
    // Another document, from the Files panel: renamed, Open Recent
    // following it, while the window keeps its own.
    let other = dir.join("notes.md").to_string_lossy().into_owned();
    std::fs::write(&other, "notes").unwrap();
    call(&w, "add_recent", json!({ "path": other })).unwrap();
    let moved = call(&w, "rename_file", json!({ "path": other, "name": "ideas" })).unwrap();
    let ideas = dir.join("ideas.md").to_string_lossy().into_owned();
    assert_eq!(moved, json!(ideas));
    assert_eq!(std::fs::read_to_string(&ideas).unwrap(), "notes");
    assert_eq!(app.state::<AppState>().recent.lock().unwrap()[0], ideas);
    assert_eq!(app.state::<AppState>().paths.lock().unwrap().get("main"), Some(&to));
    std::fs::remove_dir_all(dir).ok();
    std::fs::remove_dir_all(data).ok();
}
