//! Calls the commands the way the frontend does: JSON payloads with
//! camelCase keys, or a request's bytes, through the IPC layer, on Tauri's
//! mock runtime.

use serde_json::{Value, json};
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder, mock_context, noop_assets};
use tauri::webview::InvokeRequest;
use tauri::{Listener, Manager, WebviewWindow, WebviewWindowBuilder};

use rinee_core::export::{FormulaRequest, Request, Target};
use rinee_core::rinc::math::{Mode, Standalone};
use rinee_core::session::{ResourceContext, SessionId, Version};

use crate::{AppState, DataDir, handlers};

fn app() -> (tauri::App<MockRuntime>, WebviewWindow<MockRuntime>) {
    app_in(temp_dir("data"))
}

/// An app keeping its own files in `data`.
fn app_in(data: std::path::PathBuf) -> (tauri::App<MockRuntime>, WebviewWindow<MockRuntime>) {
    let app = mock_builder()
        .manage(AppState::default())
        .manage(DataDir(data))
        .manage(crate::update::Updates::default())
        .invoke_handler(handlers())
        .build(mock_context(noop_assets()))
        .expect("mock app");
    let window = WebviewWindowBuilder::new(&app, "main", Default::default()).build().expect("window");
    (app, window)
}

fn call(window: &WebviewWindow<MockRuntime>, cmd: &str, args: Value) -> Result<Value, Value> {
    invoke(window, cmd, InvokeBody::Json(args))
}

/// Calls `cmd` with raw bytes, as the frontend sends a `Uint8Array`.
fn call_bytes(window: &WebviewWindow<MockRuntime>, cmd: &str, bytes: Vec<u8>) -> Result<Value, Value> {
    invoke(window, cmd, InvokeBody::Raw(bytes))
}

fn invoke(window: &WebviewWindow<MockRuntime>, cmd: &str, body: InvokeBody) -> Result<Value, Value> {
    let request = InvokeRequest {
        cmd: cmd.into(),
        callback: CallbackFn(0),
        error: CallbackFn(1),
        // The app's own origin, where app commands are allowed.
        url: if cfg!(windows) { "http://tauri.localhost" } else { "tauri://localhost" }.parse().unwrap(),
        body,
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
    let path = dir.join("doc.rin").to_string_lossy().into_owned();
    let written = call(&w, "write_file", json!({ "path": path, "text": "# Hi\r\n" })).unwrap();
    let modified = written.as_u64().expect("modification time");
    let opened = call(&w, "read_file", json!({ "path": path })).unwrap();
    assert_eq!(opened, json!({ "path": path, "text": "# Hi\n", "modified": modified }));
    assert_eq!(call(&w, "file_modified", json!({ "path": path })).unwrap(), json!(modified));
    assert!(call(&w, "read_file", json!({ "path": dir.join("missing.rin") })).is_err());
    assert_eq!(call(&w, "file_modified", json!({ "path": dir.join("missing.rin") })).unwrap(), Value::Null);
    // Reading makes line endings `\n` and drops a byte order mark; saving
    // writes exactly the editor's text.
    let win = dir.join("win.rin");
    std::fs::write(&win, "\u{feff}# Hi\r\n\r\nold\r\n").unwrap();
    assert_eq!(call(&w, "read_file", json!({ "path": win })).unwrap()["text"], "# Hi\n\nold\n");
    call(&w, "write_file", json!({ "path": win, "text": "# Hi\n\nnew\n" })).unwrap();
    assert_eq!(std::fs::read_to_string(&win).unwrap(), "# Hi\n\nnew\n");
    // rinee opens and saves only Rin documents.
    for name in ["notes.md", "notes.txt", "notes"] {
        let other = dir.join(name);
        std::fs::write(&other, "# Hi\n").unwrap();
        let err = call(&w, "read_file", json!({ "path": other })).unwrap_err().to_string();
        assert!(err.contains("is not a Rin document"), "{err}");
        assert!(call(&w, "write_file", json!({ "path": other, "text": "x" })).is_err());
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "# Hi\n");
    }
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn saving_over_changes_made_elsewhere_needs_confirmation() {
    let (_app, w) = app();
    let dir = temp_dir("conflict");
    let path = dir.join("doc.rin").to_string_lossy().into_owned();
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
    let doc = dir.join("doc.rin").to_string_lossy().into_owned();
    let shown = call(&w, "image_src", json!({ "docPath": doc, "path": "a.svg" })).unwrap();
    assert!(shown["src"].as_str().unwrap().starts_with("data:image/svg+xml;base64,"), "{shown}");
    assert_eq!(shown["size"], json!(null));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn pasted_and_dropped_images() {
    let (_app, w) = app();
    let dir = temp_dir("assets");
    let doc = dir.join("doc.rin").to_string_lossy().into_owned();
    let pasted = call(
        &w,
        "save_image",
        json!({ "docPath": doc, "name": "image.png", "dataUrl": "data:image/png;base64,iVBORw0K" }),
    );
    assert_eq!(pasted.unwrap(), json!("assets/image.png"));
    call(&w, "remove_asset", json!({ "docPath": doc, "path": "assets/image.png" })).unwrap();
    assert!(!dir.join("assets/image.png").exists());
    let src = dir.join("figure.gif");
    std::fs::write(&src, b"GIF89a").unwrap();
    let dropped = call(&w, "import_image", json!({ "docPath": doc, "path": src }));
    assert_eq!(dropped.unwrap(), json!({ "path": "figure.gif", "copied": false }));
    std::fs::remove_dir_all(dir).ok();
}

/// Only an image the app copied beside a document is removed, once: not
/// one that was there already, of whatever name.
#[test]
fn only_images_the_app_stored_are_removed() {
    let (_app, w) = app();
    let dir = temp_dir("remove");
    let doc = dir.join("doc.rin").to_string_lossy().into_owned();
    let remove = |path: &str| call(&w, "remove_asset", json!({ "docPath": doc, "path": path }));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("assets/theirs.png"), b"x").unwrap();
    assert!(remove("assets/theirs.png").is_err());
    assert!(dir.join("assets/theirs.png").exists());
    let outside = temp_dir("remove-src");
    std::fs::write(outside.join("chart.png"), b"x").unwrap();
    let dropped = call(&w, "import_image", json!({ "docPath": doc, "path": outside.join("chart.png") })).unwrap();
    assert_eq!(dropped, json!({ "path": "assets/chart.png", "copied": true }));
    remove("assets/chart.png").unwrap();
    assert!(!dir.join("assets/chart.png").exists());
    // Gone, and no longer the app's to remove: one of that name put there
    // since stays.
    std::fs::write(dir.join("assets/chart.png"), b"y").unwrap();
    assert!(remove("assets/chart.png").is_err());
    assert!(dir.join("assets/chart.png").exists());
    // One kept, now that it is linked, is no longer the app's to remove.
    let url = "data:image/png;base64,iVBORw0K";
    let pasted = call(&w, "save_image", json!({ "docPath": doc, "name": "kept.png", "dataUrl": url })).unwrap();
    call(&w, "keep_assets", json!({ "docPath": doc, "paths": [pasted] })).unwrap();
    assert!(remove("assets/kept.png").is_err());
    assert!(dir.join("assets/kept.png").exists());
    std::fs::remove_dir_all(dir).ok();
    std::fs::remove_dir_all(outside).ok();
}

/// The bytes of a request typesetting `math`, beside `doc`, in `font`.
fn formula_request(math: &str, mode: Mode, doc: Option<&str>, font: Option<&str>) -> Vec<u8> {
    let formula = Standalone::parse(math, mode).encode();
    FormulaRequest { context: ResourceContext::new(doc.map(str::to_owned)), font: font.map(str::to_owned), formula }
        .encode()
}

#[test]
fn formulas_are_typeset_as_svg() {
    let (_app, w) = app();
    let svg = call_bytes(&w, "render_math", formula_request("x^2", Mode::Inline, None, None)).unwrap();
    assert!(svg.as_str().unwrap().starts_with("<svg"), "{svg}");
    // One with errors is shown as written.
    assert_eq!(
        call_bytes(&w, "render_math", formula_request("e^-x^2", Mode::Display, None, None)).unwrap(),
        Value::Null
    );
}

/// Only a formula request carrying a formula's frame of this build, whose
/// spans are in its source, is typeset.
#[test]
fn render_math_takes_only_a_valid_request() {
    let (_app, w) = app();
    let refused = |r: Result<Value, Value>| r.unwrap_err().to_string();
    assert!(
        refused(call(&w, "render_math", json!({ "math": "x", "display": false }))).contains("not a request's bytes")
    );
    assert!(refused(call_bytes(&w, "render_math", vec![0; 3])).contains("malformed"));
    let analysis = rinee_core::rinc::analyze("$x$").encode();
    let as_formula = FormulaRequest { context: ResourceContext::new(None), font: None, formula: analysis }.encode();
    assert!(refused(call_bytes(&w, "render_math", as_formula)).contains("not a frame from this build"));
    let mut formula = Standalone::parse("x^2", Mode::Inline);
    formula.parsed.formula.lines[0].expr.span = 0..9;
    let past = FormulaRequest { context: ResourceContext::new(None), font: None, formula: formula.encode() }.encode();
    assert!(refused(call_bytes(&w, "render_math", past)).contains("FormulaSpan"));
}

#[test]
fn charts_are_drawn_from_the_version_of_their_file_the_window_holds() {
    use rinee_core::export::{ChartRequest, DataRequest, DrawRequest};
    let (_app, w) = app();
    let dir = temp_dir("charts");
    std::fs::write(dir.join("s.csv"), "m,v\n1,3\n2,5\n").unwrap();
    let context = ResourceContext::new(Some(dir.join("doc.rin").to_string_lossy().into_owned()));
    let page = call(&w, "open_data", json!({})).unwrap().as_u64().unwrap();
    let read = |number: u64| {
        let paths = vec!["s.csv".to_owned(), "gone.csv".to_owned()];
        let r = DataRequest { page, number, generation: number, context: context.clone(), paths };
        call_bytes(&w, "read_data_files", r.encode()).unwrap()
    };
    let draw = |source: &str, context: &ResourceContext, version: u64| {
        let (font, source) = (None, source.to_owned());
        let r = ChartRequest { context: context.clone(), font, paper: rinee_core::pdf::Paper::A4, em: 11.0, source };
        call_bytes(&w, "render_chart", DrawRequest::encode(page, version, &r.encode())).unwrap()
    };
    let chart = "@chart(\"s.csv\", x=\"m\")\n@bar(\"v\")\n@end(chart)\n";
    let points = chart.replace("bar", "scatter");
    let pie = "@chart(\"s.csv\", category=\"m\")\n@pie(\"v\")\n@end(chart)\n";
    assert_eq!(draw(chart, &context, 1), Value::Null, "not read yet");
    read(1);
    for source in [chart, &points, pie] {
        let drawn = draw(source, &context, 1);
        assert!(drawn["html"].as_str().unwrap().starts_with("<svg "), "{drawn}");
        assert_eq!(drawn["errors"], json!([]));
    }
    let table = draw("@table(\"s.csv\", columns=[\"v\"])", &context, 1);
    assert!(
        table["html"]
            .as_str()
            .unwrap()
            .contains("<tbody><tr><td data-cell=\"1,0\" style=\"text-align:left\">3</td></tr>"),
        "{table}"
    );
    assert_eq!(table["columns"], json!(["v"]));
    // A change to the file shows once it is read again, not before.
    std::fs::write(dir.join("s.csv"), "m,w\n1,3\n").unwrap();
    assert!(draw(chart, &context, 1)["html"].is_string());
    read(2);
    assert_eq!(draw(chart, &context, 1), Value::Null, "version 1 is held no more");
    let changed = draw(chart, &context, 2);
    assert_eq!(changed["html"], Value::Null);
    // At the column's string in the source.
    let at = chart.find("\"v\"").unwrap();
    assert_eq!(
        changed["errors"],
        json!([{ "start": at, "end": at + 3, "message": "`s.csv` has no column `v`", "help": "its header names `m`, `w`" }])
    );
    let gone = draw(&chart.replace("s.csv", "gone.csv"), &context, 2);
    assert_eq!(gone["errors"][0]["message"], "can't read the file `gone.csv`");
    // Another document's request draws nothing from this one's files.
    assert_eq!(draw(chart, &ResourceContext::new(None), 2), Value::Null);
    assert!(call_bytes(&w, "render_chart", vec![0; 3]).unwrap_err().to_string().contains("malformed"));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_documents_data_files_are_read_for_the_windows_page() {
    let (app, w) = app();
    let dir = temp_dir("data");
    std::fs::write(dir.join("s.csv"), "m,v\nJan,3\n").unwrap();
    let context = ResourceContext::new(Some(dir.join("doc.rin").to_string_lossy().into_owned()));
    let read = |page: u64, number: u64, paths: &[&str]| {
        let paths = paths.iter().map(|p| (*p).to_owned()).collect();
        let r = rinee_core::export::DataRequest { page, number, generation: 0, context: context.clone(), paths };
        call_bytes(&w, "read_data_files", r.encode()).unwrap()
    };
    let page = call(&w, "open_data", json!({})).unwrap().as_u64().unwrap();
    assert_eq!(read(page, 1, &["s.csv", "gone.csv"]), json!([1, 1]), "a missing file has a version too");
    assert_eq!(read(page, 3, &["s.csv", "./s.csv", "t.csv"]), json!([1, 1, 3]));
    assert_eq!(read(page, 2, &["s.csv"]), Value::Null, "a later one has come");
    assert_eq!(read(page, 4, &[]), json!([]));
    // The page loads again, and the old one's request comes late.
    let again = call(&w, "open_data", json!({})).unwrap().as_u64().unwrap();
    assert_ne!(again, page);
    assert_eq!(read(page, 9, &["s.csv"]), Value::Null);
    assert_eq!(read(again, 1, &["s.csv"]), json!([1]));
    assert!(call_bytes(&w, "read_data_files", vec![0; 3]).unwrap_err().to_string().contains("malformed"));
    // What the frontend never asks for: nothing outside the folder is read.
    let state = app.state::<AppState>();
    std::fs::write(dir.join("notes.txt"), "secret").unwrap();
    let outside = ["../s.csv", "/etc/passwd", "notes.txt"];
    read(again, 2, &outside);
    for path in outside {
        let source = state.data.get("main", again, &context, path, 2).unwrap();
        assert_eq!(source.table, Err(rinee_core::csv::Unread::Missing), "{path}");
    }
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_formulas_text_is_set_in_the_font_beside_the_document() {
    let (_app, w) = app();
    let dir = temp_dir("math-font");
    std::fs::create_dir_all(dir.join("fonts")).unwrap();
    std::fs::write(dir.join("fonts/mono.ttf"), include_bytes!("../../rinpdf/fonts/NotoSansMono-Regular.ttf")).unwrap();
    let doc = dir.join("doc.rin").to_string_lossy().into_owned();
    let svg = |font: Option<&str>| {
        let request = formula_request("\"if\" x", Mode::Inline, Some(&doc), font);
        call_bytes(&w, "render_math", request).unwrap().as_str().unwrap().to_owned()
    };
    let width = |svg: &str| svg.split("width=\"").nth(1).unwrap().split("em").next().unwrap().parse::<f32>().unwrap();
    // Two monospaced letters and an x, wider than in STIX Two Text.
    assert!(width(&svg(Some("Noto Sans Mono"))) > width(&svg(None)) + 0.4);
    // A font that isn't found leaves it in STIX Two Text; the export says why.
    assert_eq!(svg(Some("No Such Family")), svg(None));
    std::fs::remove_dir_all(dir).ok();
}

/// The bytes of a request exporting `source`, beside `doc`, to `target`:
/// revision 7 of session 2.
fn export_request(source: &str, doc: Option<&str>, target: Target) -> Vec<u8> {
    Request {
        version: Version { session: SessionId(2), revision: 7 },
        context: ResourceContext::new(doc.map(str::to_owned)),
        target,
        analysis: rinee_core::rinc::analyze(source).encode(),
    }
    .encode()
}

#[test]
fn export_pdf_writes_a_file() {
    let (_app, w) = app();
    let dir = temp_dir("pdf");
    let out = dir.join("out.pdf").to_string_lossy().into_owned();
    let request = export_request("# Title\n\nHello $x$.", None, Target::File(out.clone()));
    let context = Request::decode(&request).unwrap().context.id();
    let exported = call_bytes(&w, "export_pdf", request).unwrap();
    assert_eq!(exported, json!({ "session": 2, "revision": 7, "context": context, "warnings": [] }));
    assert!(std::fs::read(&out).unwrap().starts_with(b"%PDF"));
    let missing = dir.join("no/such/dir/out.pdf").to_string_lossy().into_owned();
    assert!(call_bytes(&w, "export_pdf", export_request("x", None, Target::File(missing))).is_err());
    std::fs::remove_dir_all(dir).ok();
}

/// Only the bytes of an export request to a file, carrying a frame of
/// this build that holds Rin's invariants, are exported.
#[test]
fn export_pdf_takes_only_a_valid_request() {
    let (_app, w) = app();
    let dir = temp_dir("pdf-request");
    let out = dir.join("out.pdf").to_string_lossy().into_owned();
    let refused = |r: Result<Value, Value>| r.unwrap_err().to_string();
    let args = json!({ "source": "x", "docPath": null, "outPath": out });
    assert!(refused(call(&w, "export_pdf", args)).contains("not a request's bytes"));
    assert!(refused(call_bytes(&w, "export_pdf", vec![0; 3])).contains("malformed"));
    let mut corrupt = export_request("x", None, Target::File(out.clone()));
    *corrupt.last_mut().unwrap() ^= 1;
    assert!(refused(call_bytes(&w, "export_pdf", corrupt)).contains("not a frame from this build"));
    let print = export_request("x", None, Target::Print("x".to_owned()));
    assert!(refused(call_bytes(&w, "export_pdf", print)).contains("not an export to a file"));
    assert!(!std::path::Path::new(&out).exists(), "no PDF");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn export_pdf_fails_on_errors_and_reports_warnings() {
    let (_app, w) = app();
    let dir = temp_dir("pdf-diagnostics");
    let out = dir.join("out.pdf").to_string_lossy().into_owned();
    let export = |source: &str| call_bytes(&w, "export_pdf", export_request(source, None, Target::File(out.clone())));
    let err = export("# T\n\nSee $x + (y$.\n").unwrap_err();
    assert_eq!(err, json!(["Line 3: unclosed `(`"]));
    assert!(!std::path::Path::new(&out).exists(), "no PDF");
    let warnings = export("See $@(x)$.\n").unwrap()["warnings"].clone();
    assert_eq!(warnings.as_array().map(Vec::len), Some(1), "{warnings}");
    assert!(std::fs::read(&out).unwrap().starts_with(b"%PDF"));
    std::fs::remove_dir_all(dir).ok();
}

/// Wrong only once laid out, when a file could have been begun.
#[test]
fn a_layout_no_page_can_hold_leaves_the_pdf_already_there() {
    let (_app, w) = app();
    let dir = temp_dir("pdf-layout");
    let out = dir.join("out.pdf").to_string_lossy().into_owned();
    std::fs::write(&out, b"what was there").unwrap();
    let note = format!("Cited[^n].\n\n[^n]: $@mat({})$\n", ["1"; 90].join("; "));
    let refused = call_bytes(&w, "export_pdf", export_request(&note, None, Target::File(out.clone()))).unwrap_err();
    assert!(
        refused.to_string().contains("Line 1: this line, or one of its footnote, is too tall for a page"),
        "{refused}"
    );
    assert_eq!(std::fs::read(&out).unwrap(), b"what was there");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn export_pdf_draws_the_images_beside_the_document() {
    let (_app, w) = app();
    let dir = temp_dir("pdf-image");
    // A 1 × 1 gray PNG.
    let png = b"\x89PNG\x0d\x0a\x1a\x0a\x00\x00\x00\x0dIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x00\x00\x00\x00\x3a\x7e\x9bU\x00\x00\x00\x0aIDATx\x9cch\x00\x00\x00\x82\x00\x81w\xcdr\xb6\x00\x00\x00\x00IEND\xaeB\x60\x82";
    std::fs::write(dir.join("dot.png"), png).unwrap();
    let doc = dir.join("doc.rin").to_string_lossy().into_owned();
    let out = dir.join("out.pdf").to_string_lossy().into_owned();
    call_bytes(
        &w,
        "export_pdf",
        export_request("@img(\"dot.png\", caption=\"Dot\")\n", Some(&doc), Target::File(out.clone())),
    )
    .unwrap();
    let pdf = String::from_utf8_lossy(&std::fs::read(&out).unwrap()).into_owned();
    assert!(pdf.contains("/Subtype /Image /Width 1 /Height 1"), "the image is drawn");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn export_pdf_draws_the_charts_beside_the_document() {
    let (_app, w) = app();
    let dir = temp_dir("pdf-chart");
    std::fs::write(dir.join("s.csv"), "m,v\nJan,3\n").unwrap();
    let doc = dir.join("doc.rin").to_string_lossy().into_owned();
    let out = dir.join("out.pdf").to_string_lossy().into_owned();
    let export =
        |source: &str| call_bytes(&w, "export_pdf", export_request(source, Some(&doc), Target::File(out.clone())));
    export("@chart(\"s.csv\", x=\"m\")\n@bar(\"v\")\n@end(chart)\n").unwrap();
    assert!(std::fs::read(&out).unwrap().starts_with(b"%PDF"));
    let refused = export("@chart(\"gone.csv\", x=\"m\")\n@bar(\"v\")\n@end(chart)\n").unwrap_err().to_string();
    assert!(refused.contains("Line 1: can't read the file `gone.csv`"), "{refused}");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn export_pdf_sets_the_font_beside_the_document_or_fails() {
    let (_app, w) = app();
    let dir = temp_dir("pdf-font");
    std::fs::create_dir_all(dir.join("fonts")).unwrap();
    std::fs::write(dir.join("fonts/mono.ttf"), include_bytes!("../../rinpdf/fonts/NotoSansMono-Regular.ttf")).unwrap();
    let doc = dir.join("doc.rin").to_string_lossy().into_owned();
    let out = dir.join("out.pdf").to_string_lossy().into_owned();
    let export =
        |source: &str| call_bytes(&w, "export_pdf", export_request(source, Some(&doc), Target::File(out.clone())));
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
fn dirty_flag_and_pending_open() {
    let (app, w) = app();
    call(&w, "set_document", json!({ "dirty": true })).unwrap();
    // Each window has its own unsaved changes.
    let other = WebviewWindowBuilder::new(&app, "w2", Default::default()).build().expect("window");
    let dirty = || app.state::<AppState>().dirty.lock().unwrap().clone();
    assert_eq!(dirty(), ["main".to_owned()].into());
    call(&other, "set_document", json!({ "dirty": true, "path": "/d/a.rin" })).unwrap();
    call(&w, "set_document", json!({ "dirty": false })).unwrap();
    assert_eq!(dirty(), ["w2".to_owned()].into());
    // A file already showing in a window brings that window forward.
    assert_eq!(call(&w, "show_document", json!({ "path": "/d/a.rin" })).unwrap(), json!(true));
    assert_eq!(call(&w, "show_document", json!({ "path": "/d/b.rin" })).unwrap(), json!(false));
    call(&other, "set_document", json!({ "dirty": true, "path": null })).unwrap();
    assert_eq!(call(&w, "show_document", json!({ "path": "/d/a.rin" })).unwrap(), json!(false));
    assert_eq!(call(&w, "take_pending_open", json!({})).unwrap(), Value::Null);
    call(&w, "set_title", json!({ "title": "doc.rin — rinee" })).unwrap();
}

#[test]
fn files_go_to_the_window_that_opens_them() {
    let (app, w) = app();
    // A window in use asks for a new one, which takes the file when ready.
    call(&w, "open_in_new_window", json!({ "path": "/d/a.rin" })).unwrap();
    let a = app.get_webview_window("doc-2").expect("new window");
    assert_eq!(call(&w, "take_pending_open", json!({})).unwrap(), Value::Null);
    assert_eq!(call(&a, "take_pending_open", json!({})).unwrap(), json!("/d/a.rin"));
    assert_eq!(call(&a, "take_pending_open", json!({})).unwrap(), Value::Null);

    // From the system, the active window gets the first file (also kept
    // for it, in case it is still starting) and the rest get new windows.
    let (tx, rx) = std::sync::mpsc::channel();
    for window in [&w, &a] {
        let (tx, label) = (tx.clone(), window.label().to_owned());
        window.listen("open-file", move |e| tx.send((label.clone(), e.payload().to_owned())).unwrap());
    }
    crate::open_files(app.handle(), vec!["/d/b.rin".into(), "/d/c.rin".into()]);
    let got: Vec<(String, String)> = rx.try_iter().collect();
    assert_eq!(got.len(), 1);
    let (label, payload) = &got[0];
    assert_eq!(payload, "\"/d/b.rin\"");
    let first = app.get_webview_window(label).unwrap();
    assert_eq!(call(&first, "take_pending_open", json!({})).unwrap(), json!("/d/b.rin"));
    let c = app.get_webview_window("doc-3").expect("a window for the second file");
    assert_eq!(call(&c, "take_pending_open", json!({})).unwrap(), json!("/d/c.rin"));
}

#[test]
fn recovery_round_trip() {
    let dir = temp_dir("recovery");
    let (_app, w) = app_in(dir.clone());
    assert_eq!(call(&w, "take_recovery", json!({})).unwrap(), Value::Null);
    call(&w, "save_recovery", json!({ "path": "/d/a.rin", "text": "unsaved" })).unwrap();
    assert_eq!(call(&w, "take_recovery", json!({})).unwrap(), json!({ "path": "/d/a.rin", "text": "unsaved" }));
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
    for path in ["/w/report/notes.rin", "/w/plan/notes.rin", "/w/report/notes.rin"] {
        call(&w, "add_recent", json!({ "path": path })).unwrap();
    }
    let saved: Vec<String> = serde_json::from_slice(&std::fs::read(dir.join("recent.json")).unwrap()).unwrap();
    assert_eq!(saved, ["/w/report/notes.rin", "/w/plan/notes.rin"]);
    let listed = app.state::<AppState>().recent.lock().unwrap().clone();
    assert_eq!(listed, saved);

    // Choosing one asks the window to open it.
    let (tx, rx) = std::sync::mpsc::channel();
    w.listen("open-file", move |e| tx.send(e.payload().to_owned()).unwrap());
    crate::on_menu(app.handle(), "recent:1");
    assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(1)).unwrap(), "\"/w/plan/notes.rin\"");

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
    call(&w, "set_menu_checked", json!({ "id": "toggle_pair_brackets", "checked": true })).unwrap();
    call(&other, "set_menu_checked", json!({ "id": "toggle_pair_brackets", "checked": true })).unwrap();
    let got: Vec<(String, String)> = rx.try_iter().collect();
    assert_eq!(got, [("doc-2".to_owned(), r#"{"id":"toggle_pair_brackets","checked":true}"#.to_owned())]);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn renaming_follows_the_document() {
    let data = temp_dir("rename-data");
    let (app, w) = app_in(data.clone());
    let dir = temp_dir("rename");
    let path = dir.join("draft.rin").to_string_lossy().into_owned();
    std::fs::write(&path, "x").unwrap();
    call(&w, "add_recent", json!({ "path": path })).unwrap();
    call(&w, "add_recent", json!({ "path": "/w/other.rin" })).unwrap();
    call(&w, "set_document", json!({ "dirty": false, "path": path })).unwrap();
    let renamed = call(&w, "rename_document", json!({ "path": path, "name": "final" })).unwrap();
    let to = dir.join("final.rin").to_string_lossy().into_owned();
    assert_eq!(renamed, json!(to));
    assert_eq!(*app.state::<AppState>().recent.lock().unwrap(), ["/w/other.rin", to.as_str()]);
    assert_eq!(app.state::<AppState>().paths.lock().unwrap().get("main"), Some(&to));
    assert!(call(&w, "rename_document", json!({ "path": to, "name": "a/b" })).is_err());
    // Another document, from the Files panel: renamed, Open Recent
    // following it, while the window keeps its own.
    let other = dir.join("notes.rin").to_string_lossy().into_owned();
    std::fs::write(&other, "notes").unwrap();
    call(&w, "add_recent", json!({ "path": other })).unwrap();
    let moved = call(&w, "rename_file", json!({ "path": other, "name": "ideas" })).unwrap();
    let ideas = dir.join("ideas.rin").to_string_lossy().into_owned();
    assert_eq!(moved, json!(ideas));
    assert_eq!(std::fs::read_to_string(&ideas).unwrap(), "notes");
    assert_eq!(app.state::<AppState>().recent.lock().unwrap()[0], ideas);
    assert_eq!(app.state::<AppState>().paths.lock().unwrap().get("main"), Some(&to));
    std::fs::remove_dir_all(dir).ok();
    std::fs::remove_dir_all(data).ok();
}

#[test]
fn a_window_asks_for_the_update_state() {
    let (app, w) = app();
    let info = app.package_info();
    let state = call(&w, "update_state", json!({})).unwrap();
    assert_eq!(state["appName"], json!(info.name));
    assert_eq!(state["version"], json!(info.version.to_string()));
    assert_eq!(state["status"], json!({ "kind": "upToDate" }));
    assert_eq!(state["includeDev"], json!(false));
    assert_eq!(state["lastChecked"], Value::Null);
    assert_eq!(state.get("notice"), Some(&Value::Null));
}

#[test]
fn nothing_downloads_without_an_update() {
    let (_app, w) = app();
    assert_eq!(call(&w, "download_update", json!({})), Err(json!("There is no update to download")));
    assert_eq!(call(&w, "update_state", json!({})).unwrap()["status"], json!({ "kind": "upToDate" }));
}

#[test]
fn closing_no_update_notice_changes_nothing() {
    let (_app, w) = app();
    assert_eq!(call(&w, "update_state", json!({})).unwrap()["notice"], Value::Null);
    assert_eq!(call(&w, "dismiss_update_notice", json!({})), Ok(Value::Null));
    assert_eq!(call(&w, "update_state", json!({})).unwrap()["notice"], Value::Null);
}

#[test]
fn restarting_needs_an_update_ready() {
    let (app, w) = app();
    let quits = std::sync::Arc::new(std::sync::Mutex::new(0));
    let counted = quits.clone();
    app.listen_any("menu", move |e| {
        if e.payload() == "\"quit\"" {
            *counted.lock().unwrap() += 1;
        }
    });
    assert_eq!(call(&w, "restart_to_update", json!({})), Err(json!("There is no update ready")));
    assert_eq!(*app.state::<AppState>().restart.lock().unwrap(), None);
    assert_eq!(*quits.lock().unwrap(), 0);
}

#[test]
fn a_quit_kept_from_closing_stops_the_restart() {
    let (app, w) = app();
    *app.state::<AppState>().restart.lock().unwrap() = Some(Vec::new());
    assert_eq!(call(&w, "cancel_quit", json!({})), Ok(Value::Null));
    assert_eq!(*app.state::<AppState>().restart.lock().unwrap(), None);
}

#[test]
fn a_restart_remembers_the_documents_it_closes() {
    let (app, w) = app();
    *app.state::<AppState>().restart.lock().unwrap() = Some(Vec::new());
    // The window says which file it shows as it closes: one just saved
    // may not have reached the backend yet.
    call(&w, "close_window", json!({ "path": "/docs/a.rin" })).unwrap();
    let closed = app.state::<AppState>().restart.lock().unwrap().clone();
    assert_eq!(closed, Some(vec![("main".to_owned(), "/docs/a.rin".to_owned())]));
}

#[test]
fn release_notes_open_only_for_a_release_offered() {
    let (_app, w) = app();
    assert_eq!(call(&w, "open_release_notes", json!({})), Err(json!("There is no release to show")));
}

/// Counts the events named `event` the app sends.
fn count(
    app: &tauri::App<MockRuntime>,
    event: &str,
    payload: Option<&'static str>,
) -> std::sync::Arc<std::sync::Mutex<usize>> {
    let n = std::sync::Arc::new(std::sync::Mutex::new(0));
    let counted = n.clone();
    app.listen_any(event, move |e| {
        if payload.is_none_or(|p| e.payload() == p) {
            *counted.lock().unwrap() += 1;
        }
    });
    n
}

#[test]
fn restart_to_update_quits_every_document_window() {
    let (app, w) = app();
    crate::update::make_ready(app.handle(), "9.0.0");
    let quits = count(&app, "menu", Some("\"quit\""));
    assert_eq!(call(&w, "restart_to_update", json!({})), Ok(Value::Null));
    assert_eq!(*quits.lock().unwrap(), 1);
    // A second click keeps what the first's quit has closed so far.
    app.state::<AppState>().restart.lock().unwrap().as_mut().unwrap().push(("doc-2".into(), "/docs/b.rin".into()));
    assert_eq!(call(&w, "restart_to_update", json!({})), Ok(Value::Null));
    let closed = app.state::<AppState>().restart.lock().unwrap().clone();
    assert_eq!(closed, Some(vec![("doc-2".to_owned(), "/docs/b.rin".to_owned())]));
}

#[test]
fn a_ready_update_checks_no_more() {
    let (app, w) = app();
    crate::update::make_ready(app.handle(), "9.0.0");
    let before = call(&w, "update_state", json!({})).unwrap();
    let events = count(&app, "update", None);
    call(&w, "check_for_updates", json!({})).unwrap();
    // Time for a check to have started, had it.
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert_eq!(*events.lock().unwrap(), 0);
    assert_eq!(call(&w, "update_state", json!({})).unwrap(), before);
}
