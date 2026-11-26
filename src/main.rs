mod app;
mod dom;
mod editor;
mod tauri;

use app::App;
use leptos::prelude::*;
use wasm_bindgen::prelude::wasm_bindgen;

fn main() {
    console_error_panic_hook::set_once();
    mount_to_body(App);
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

/// Sets the selection (for end-to-end tests).
#[wasm_bindgen]
pub fn rinee_select(anchor: u32, head: u32) {
    app::testing::select(anchor, head);
}
