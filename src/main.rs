mod app;
mod dom;
mod editor;
mod table_controls;
mod tauri;
mod update;

use app::App;
use leptos::prelude::*;
use wasm_bindgen::prelude::wasm_bindgen;

fn main() {
    console_error_panic_hook::set_once();
    if tauri::window_label().as_deref() == Some(update::WINDOW) {
        mount_to_body(update::UpdatesWindow);
    } else {
        mount_to_body(App);
    }
}

/// The document source (for end-to-end tests).
#[wasm_bindgen]
pub fn rinee_text() -> String {
    app::testing::text()
}

/// Replaces the document (for end-to-end tests).
#[wasm_bindgen]
pub fn rinee_load(text: &str) {
    app::testing::load(text);
}

/// `[anchor, head]` of the selection (for end-to-end tests).
#[wasm_bindgen]
pub fn rinee_selection() -> Vec<u32> {
    app::testing::selection()
}

/// The cells selected, `[row, column, row, column]` from the active one, or
/// empty (for end-to-end tests).
#[wasm_bindgen]
pub fn rinee_cells() -> Vec<u32> {
    app::testing::cells()
}

/// Sets the selection (for end-to-end tests).
#[wasm_bindgen]
pub fn rinee_select(anchor: u32, head: u32) {
    app::testing::select(anchor, head);
}
