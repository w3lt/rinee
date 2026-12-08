//! Bindings to the Tauri JavaScript API (`window.__TAURI__`).
//!
//! Every call fails gracefully when the page runs in a plain browser, so the
//! editor still works there for development.

use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "core"], js_name = invoke, catch)]
    async fn invoke_raw(cmd: &str, args: JsValue) -> Result<JsValue, JsValue>;

    /// The window this page is in.
    type WebviewWindow;

    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "webviewWindow"], js_name = getCurrentWebviewWindow)]
    fn current_window() -> WebviewWindow;

    #[wasm_bindgen(method, getter)]
    fn label(this: &WebviewWindow) -> JsValue;

    #[wasm_bindgen(method, js_name = outerSize, catch)]
    async fn outer_size_raw(this: &WebviewWindow) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(method, js_name = listen, catch)]
    async fn listen_raw(
        this: &WebviewWindow,
        event: &str,
        handler: &Closure<dyn FnMut(JsValue)>,
    ) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "dialog"], js_name = open, catch)]
    async fn dialog_open_raw(options: JsValue) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "dialog"], js_name = save, catch)]
    async fn dialog_save_raw(options: JsValue) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "dialog"], js_name = message, catch)]
    async fn dialog_message_raw(message: &str, options: JsValue) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "opener"], js_name = openUrl, catch)]
    async fn open_url_raw(url: &str) -> Result<JsValue, JsValue>;
}

/// The label of the window this page is in; `None` outside the app.
pub fn window_label() -> Option<String> {
    available().then(|| current_window().label().as_string()).flatten()
}

/// Whether the page runs inside the Tauri app.
pub fn available() -> bool {
    let w = web_sys::window().expect("no window");
    js_sys::Reflect::get(&w, &"__TAURI__".into()).is_ok_and(|v| !v.is_undefined())
}

fn error_text(e: JsValue) -> String {
    e.as_string()
        .or_else(|| js_sys::Reflect::get(&e, &"message".into()).ok().and_then(|m| m.as_string()))
        .unwrap_or_else(|| format!("{e:?}"))
}

/// Calls a backend command.
pub async fn invoke<A: Serialize, R: for<'de> Deserialize<'de>>(cmd: &str, args: &A) -> Result<R, String> {
    if !available() {
        return Err("not running in the rinee app".into());
    }
    let args = serde_wasm_bindgen::to_value(args).map_err(|e| e.to_string())?;
    let value = invoke_raw(cmd, args).await.map_err(rejection)?;
    serde_wasm_bindgen::from_value(value).map_err(|e| e.to_string())
}

/// Calls a backend command with a request's bytes, which Tauri sends as
/// they are rather than as JSON.
pub async fn invoke_bytes<R: for<'de> Deserialize<'de>>(cmd: &str, bytes: &[u8]) -> Result<R, String> {
    if !available() {
        return Err("not running in the rinee app".into());
    }
    let value = invoke_raw(cmd, js_sys::Uint8Array::from(bytes).into()).await.map_err(rejection)?;
    serde_wasm_bindgen::from_value(value).map_err(|e| e.to_string())
}

/// What a command rejected with: its error value, which may be a list.
fn rejection(e: JsValue) -> String {
    if let Ok(list) = serde_wasm_bindgen::from_value::<Vec<String>>(e.clone()) {
        list.join("\n")
    } else {
        error_text(e)
    }
}

/// Listens for the lifetime of the app to a backend event sent to this
/// window, or to every window.
/// How far the page starts below the window's top: its title bar, which
/// the Mac's drop positions count in.
pub async fn title_bar_height() -> f64 {
    let Some(w) = web_sys::window() else { return 0.0 };
    let window = current_window();
    if !js_sys::Reflect::get(&window, &"outerSize".into()).is_ok_and(|f| f.is_function()) {
        return 0.0;
    }
    let Ok(size) = window.outer_size_raw().await else { return 0.0 };
    let outer = js_sys::Reflect::get(&size, &"height".into()).ok().and_then(|h| h.as_f64()).unwrap_or(0.0);
    let inner = w.inner_height().ok().and_then(|h| h.as_f64()).unwrap_or(0.0);
    (outer / w.device_pixel_ratio() - inner).max(0.0)
}

pub fn listen(event: &'static str, mut handler: impl FnMut(JsValue) + 'static) {
    if !available() {
        return;
    }
    let closure = Closure::<dyn FnMut(JsValue)>::new(move |e: JsValue| {
        let payload = js_sys::Reflect::get(&e, &"payload".into()).unwrap_or(JsValue::UNDEFINED);
        handler(payload);
    });
    wasm_bindgen_futures::spawn_local(async move {
        let _ = current_window().listen_raw(event, &closure).await;
        closure.forget();
    });
}

#[derive(Serialize)]
struct Filter {
    name: &'static str,
    extensions: &'static [&'static str],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FileDialogOptions {
    filters: Vec<Filter>,
    #[serde(skip_serializing_if = "Option::is_none")]
    default_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<&'static str>,
}

/// Rin documents, the only files rinee opens and saves.
pub const RIN: (&str, &[&str]) = ("Rin Document", &["rin"]);
pub const PDF: (&str, &[&str]) = ("PDF", &["pdf"]);

pub const IMAGES: (&str, &[&str]) = ("Images", &["png", "jpg", "jpeg", "gif", "svg", "webp"]);

fn options(
    filter: (&'static str, &'static [&'static str]),
    default_path: Option<String>,
    title: Option<&'static str>,
) -> JsValue {
    let o = FileDialogOptions { filters: vec![Filter { name: filter.0, extensions: filter.1 }], default_path, title };
    serde_wasm_bindgen::to_value(&o).unwrap_or(JsValue::UNDEFINED)
}

/// Asks for a file to open; `None` if cancelled.
pub async fn pick_open(filter: (&'static str, &'static [&'static str])) -> Option<String> {
    dialog_open_raw(options(filter, None, None)).await.ok()?.as_string()
}

/// Asks where to save; `None` if cancelled.
pub async fn pick_save(
    filter: (&'static str, &'static [&'static str]),
    default_path: Option<String>,
    title: &'static str,
) -> Option<String> {
    dialog_save_raw(options(filter, default_path, Some(title))).await.ok()?.as_string()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Save,
    Discard,
    Cancel,
}

/// Asks what to do with unsaved changes.
pub async fn ask_unsaved(name: &str) -> Choice {
    if !available() {
        let ok = web_sys::window()
            .and_then(|w| w.confirm_with_message(&format!("Discard unsaved changes to {name}?")).ok())
            .unwrap_or(false);
        return if ok { Choice::Discard } else { Choice::Cancel };
    }
    #[derive(Serialize)]
    struct Buttons {
        yes: &'static str,
        no: &'static str,
        cancel: &'static str,
    }
    #[derive(Serialize)]
    struct Opts {
        title: &'static str,
        kind: &'static str,
        buttons: Buttons,
    }
    let opts = Opts {
        title: "Unsaved changes",
        kind: "warning",
        buttons: Buttons { yes: "Save", no: "Don't Save", cancel: "Cancel" },
    };
    let msg = format!("Do you want to save the changes you made to {name}?");
    let result = dialog_message_raw(&msg, serde_wasm_bindgen::to_value(&opts).unwrap_or(JsValue::UNDEFINED)).await;
    match result.ok().and_then(|v| v.as_string()).as_deref() {
        Some("Save") | Some("Yes") => Choice::Save,
        Some("Don't Save") | Some("No") => Choice::Discard,
        _ => Choice::Cancel,
    }
}

/// Asks a yes/no question with custom button labels; true for `ok`.
pub async fn ask(title: &'static str, message: &str, ok: &'static str, cancel: &'static str) -> bool {
    if !available() {
        return web_sys::window().and_then(|w| w.confirm_with_message(message).ok()).unwrap_or(false);
    }
    #[derive(Serialize)]
    struct Buttons {
        ok: &'static str,
        cancel: &'static str,
    }
    #[derive(Serialize)]
    struct Opts {
        title: &'static str,
        kind: &'static str,
        buttons: Buttons,
    }
    let opts = Opts { title, kind: "info", buttons: Buttons { ok, cancel } };
    let result = dialog_message_raw(message, serde_wasm_bindgen::to_value(&opts).unwrap_or(JsValue::UNDEFINED)).await;
    matches!(result.ok().and_then(|v| v.as_string()).as_deref(), Some(s) if s == ok || s == "Ok")
}

/// Shows an error message box (or logs, outside the app).
pub async fn show_error(title: &'static str, message: &str) {
    #[derive(Serialize)]
    struct Opts {
        title: &'static str,
        kind: &'static str,
    }
    if !available() {
        web_sys::console::error_1(&message.into());
        return;
    }
    let _ = dialog_message_raw(message, serde_wasm_bindgen::to_value(&Opts { title, kind: "error" }).unwrap()).await;
}

/// Opens a link in the default browser. In the app, the opener's scope
/// decides which links open, and a link it refuses is not opened another
/// way; outside the app, the browser opens it in a tab.
pub async fn open_url(url: &str) {
    if !available() {
        if let Some(w) = web_sys::window() {
            let _ = w.open_with_url_and_target(url, "_blank");
        }
        return;
    }
    if let Err(e) = open_url_raw(url).await {
        show_error("Cannot open the link", &format!("{url}: {}", error_text(e))).await;
    }
}
