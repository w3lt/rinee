//! Calls the commands the way the frontend does: JSON payloads with
//! camelCase keys through the IPC layer, on Tauri's mock runtime.

use serde_json::{Value, json};
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder, mock_context, noop_assets};
use tauri::webview::InvokeRequest;
use tauri::{Manager, WebviewWindow, WebviewWindowBuilder};

use crate::{AppState, handlers};

fn app() -> (tauri::App<MockRuntime>, WebviewWindow<MockRuntime>) {
    let app = mock_builder()
        .manage(AppState::default())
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
fn images_and_math() {
    let (_app, w) = app();
    let dir = temp_dir("img");
    std::fs::write(dir.join("a.svg"), "<svg/>").unwrap();
    let doc = dir.join("doc.md").to_string_lossy().into_owned();
    let src = call(&w, "image_src", json!({ "docPath": doc, "url": "a.svg" })).unwrap();
    assert!(src.as_str().unwrap().starts_with("data:image/svg+xml;base64,"));
    let svg = call(&w, "render_math", json!({ "math": "x^2", "display": false })).unwrap();
    assert!(svg.as_str().unwrap().starts_with("<svg"));
    assert!(call(&w, "render_math", json!({ "math": "frac(", "display": true })).is_err());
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
fn export_pdf_writes_a_file() {
    let (_app, w) = app();
    let dir = temp_dir("pdf");
    let out = dir.join("out.pdf").to_string_lossy().into_owned();
    let warnings =
        call(&w, "export_pdf", json!({ "markdown": "# Title\n\nHello $x$.", "docPath": null, "outPath": out }))
            .unwrap();
    assert_eq!(warnings, json!([]));
    assert!(std::fs::read(&out).unwrap().starts_with(b"%PDF"));
    let errors = call(&w, "export_pdf", json!({ "markdown": "![](missing.png)", "docPath": null, "outPath": out }));
    assert!(errors.unwrap_err().as_array().is_some_and(|e| !e.is_empty()));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn dirty_flag_and_pending_open() {
    let (app, w) = app();
    call(&w, "set_dirty", json!({ "dirty": true })).unwrap();
    assert!(*app.state::<AppState>().dirty.lock().unwrap());
    assert_eq!(call(&w, "take_pending_open", json!({})).unwrap(), Value::Null);
    call(&w, "set_title", json!({ "title": "doc.md — rinee" })).unwrap();
}
