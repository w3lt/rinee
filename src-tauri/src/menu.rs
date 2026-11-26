//! The native menu. Custom items emit a `menu` event carrying their id;
//! the frontend acts on it.

use tauri::menu::{Menu, MenuItemBuilder, PredefinedMenuItem, SubmenuBuilder};
use tauri::{AppHandle, Runtime};

pub fn build<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Menu<R>> {
    let item = |id: &str, text: &str, accel: Option<&str>| {
        let mut b = MenuItemBuilder::with_id(id, text);
        if let Some(a) = accel {
            b = b.accelerator(a);
        }
        b.build(app)
    };

    let app_menu = SubmenuBuilder::new(app, "rinee")
        .about(None)
        .separator()
        .services()
        .separator()
        .hide()
        .hide_others()
        .show_all()
        .separator()
        // Not the predefined Quit, which exits without asking about
        // unsaved changes.
        .item(&item("quit", "Quit rinee", Some("CmdOrCtrl+Q"))?)
        .build()?;

    let file = SubmenuBuilder::new(app, "File")
        .item(&item("new", "New", Some("CmdOrCtrl+N"))?)
        .item(&item("open", "Open…", Some("CmdOrCtrl+O"))?)
        .separator()
        .item(&item("save", "Save", Some("CmdOrCtrl+S"))?)
        .item(&item("save_as", "Save As…", Some("CmdOrCtrl+Shift+S"))?)
        .separator()
        .item(&item("export_pdf", "Export PDF…", Some("CmdOrCtrl+Shift+E"))?)
        .separator()
        .close_window()
        .build()?;

    let edit = SubmenuBuilder::new(app, "Edit")
        .item(&item("undo", "Undo", Some("CmdOrCtrl+Z"))?)
        .item(&item("redo", "Redo", Some("CmdOrCtrl+Shift+Z"))?)
        .separator()
        .cut()
        .copy()
        .paste()
        .select_all()
        .separator()
        .item(&item("find", "Find…", Some("CmdOrCtrl+F"))?)
        .item(&item("find_next", "Find Next", Some("CmdOrCtrl+G"))?)
        .item(&item("find_previous", "Find Previous", Some("CmdOrCtrl+Shift+G"))?)
        .item(&item("replace", "Replace…", Some("CmdOrCtrl+Alt+F"))?)
        .build()?;

    let mut headings = SubmenuBuilder::new(app, "Heading");
    for level in 1..=6 {
        headings = headings.item(&item(
            &format!("heading_{level}"),
            &format!("Heading {level}"),
            Some(&format!("CmdOrCtrl+{level}")),
        )?);
    }
    let headings = headings.item(&item("heading_0", "Paragraph", Some("CmdOrCtrl+0"))?).build()?;

    let format = SubmenuBuilder::new(app, "Format")
        .item(&item("bold", "Bold", Some("CmdOrCtrl+B"))?)
        .item(&item("italic", "Italic", Some("CmdOrCtrl+I"))?)
        .item(&item("strike", "Strikethrough", Some("CmdOrCtrl+Shift+X"))?)
        .item(&item("highlight", "Highlight", Some("CmdOrCtrl+Shift+H"))?)
        .item(&item("code", "Inline Code", Some("CmdOrCtrl+E"))?)
        .item(&item("math", "Inline Math", Some("CmdOrCtrl+M"))?)
        .item(&item("link", "Link", Some("CmdOrCtrl+K"))?)
        .separator()
        .item(&item("color", "Text Color…", Some("CmdOrCtrl+Shift+C"))?)
        .separator()
        .item(&headings)
        .build()?;

    let window =
        SubmenuBuilder::new(app, "Window").minimize().item(&PredefinedMenuItem::fullscreen(app, None)?).build()?;

    let view = SubmenuBuilder::new(app, "View")
        .item(&item("toggle_outline", "Outline", Some("CmdOrCtrl+Shift+O"))?)
        .build()?;

    Menu::with_items(app, &[&app_menu, &file, &edit, &format, &view, &window])
}
