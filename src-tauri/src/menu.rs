//! The native menu. Custom items emit a `menu` event carrying their id;
//! the frontend acts on it.

use std::collections::HashMap;

use rinee_core::table_edit::ops::ACTIONS;
use tauri::menu::{CheckMenuItemBuilder, Menu, MenuItemBuilder, PredefinedMenuItem, Submenu, SubmenuBuilder};
use tauri::{AppHandle, Runtime};

/// Ids of File > Open Recent items: this prefix and the index in the list.
pub const RECENT: &str = "recent:";
/// The Files panel's menu for a file: its items' ids, each followed by the
/// file's path.
pub const OPEN_IN_WINDOW: &str = "open_in_window:";
pub const REVEAL: &str = "reveal:";
/// A folder's: a new document there, made by the window.
pub const NEW_IN: &str = "new_in:";
/// A document's: renamed by the window showing it, or else this one.
pub const RENAME: &str = "rename:";
/// A table's actions: this prefix and the action's id.
const TABLE: &str = "table:";
pub const CLEAR_RECENT: &str = "clear_recent";
pub const NEW_WINDOW: &str = "new_window";
/// Opens the Check for Updates window, which the app handles.
pub const CHECK_FOR_UPDATES: &str = "check_for_updates";
/// Sent to every window, which each close once their changes are resolved.
pub const QUIT: &str = "quit";

/// Settings shown with a check mark; they are on unless `checked` says
/// otherwise, except those in `OFF_BY_DEFAULT`. (The sidebars are each
/// window's: the window in front shows its own.)
pub const SETTINGS: [&str; 8] = [
    "theme_dark",
    "theme_light",
    "theme_system",
    "toggle_auto_save",
    "toggle_files",
    "toggle_outline",
    "toggle_pair_brackets",
    "toggle_spellcheck",
];
pub const OFF_BY_DEFAULT: [&str; 5] =
    ["theme_dark", "theme_light", "toggle_auto_save", "toggle_files", "toggle_outline"];

/// Makes `menu` the menu bar. On macOS its Window menu then lists the open
/// windows, to switch between them.
pub fn install<R: Runtime>(app: &AppHandle<R>, menu: Menu<R>) -> tauri::Result<()> {
    app.set_menu(menu.clone())?;
    #[cfg(target_os = "macos")]
    for item in menu.items()? {
        if let tauri::menu::MenuItemKind::Submenu(s) = item
            && s.text()? == "Window"
        {
            s.set_as_windows_menu_for_nsapp()?;
        }
    }
    Ok(())
}

/// The menu bar, with `recent` documents under File > Open Recent and the
/// `SETTINGS` checked as `checked` says.
pub fn build<R: Runtime>(
    app: &AppHandle<R>,
    recent: &[String],
    checked: &HashMap<String, bool>,
) -> tauri::Result<Menu<R>> {
    let item = |id: &str, text: &str, accel: Option<&str>| {
        let mut b = MenuItemBuilder::with_id(id, text);
        if let Some(a) = accel {
            b = b.accelerator(a);
        }
        b.build(app)
    };
    let setting = |id: &str, text: &str, accel: Option<&str>| {
        let default = !OFF_BY_DEFAULT.contains(&id);
        let mut b = CheckMenuItemBuilder::with_id(id, text).checked(checked.get(id).copied().unwrap_or(default));
        if let Some(a) = accel {
            b = b.accelerator(a);
        }
        b.build(app)
    };

    let app_menu = SubmenuBuilder::new(app, "rinee")
        .about(None)
        .item(&item(CHECK_FOR_UPDATES, "Check for Updates…", None)?)
        .separator()
        .services()
        .separator()
        .hide()
        .hide_others()
        .show_all()
        .separator()
        // Not the predefined Quit, which exits without asking about
        // unsaved changes.
        .item(&item(QUIT, "Quit rinee", Some("CmdOrCtrl+Q"))?)
        .build()?;

    let starters = SubmenuBuilder::new(app, "New from Template")
        .item(&item("new_from:report", "Technical Report", None)?)
        .item(&item("new_from:proposal", "Proposal", None)?)
        .item(&item("new_from:math", "Math Notes", None)?)
        .build()?;
    let file = SubmenuBuilder::new(app, "File")
        .item(&item("new", "New", Some("CmdOrCtrl+N"))?)
        .item(&item(NEW_WINDOW, "New Window", Some("CmdOrCtrl+Shift+N"))?)
        .item(&starters)
        .item(&item("open", "Open…", Some("CmdOrCtrl+O"))?)
        .item(&open_recent(app, recent)?)
        .item(&item("quick_open", "Quick Open…", Some("CmdOrCtrl+Shift+P"))?)
        .separator()
        .item(&item("save", "Save", Some("CmdOrCtrl+S"))?)
        .item(&item("save_as", "Save As…", Some("CmdOrCtrl+Shift+S"))?)
        .item(&item("rename", "Rename…", None)?)
        .item(&setting("toggle_auto_save", "Auto Save", None)?)
        .item(&item("revert", "Revert to Saved", None)?)
        .item(&item(
            "show_in_folder",
            if cfg!(target_os = "macos") { "Show in Finder" } else { "Show in Folder" },
            None,
        )?)
        .separator()
        .item(&item("export_pdf", "Export PDF…", Some("CmdOrCtrl+Shift+E"))?)
        .item(&item("export_pdf_again", "Export PDF Again", Some("CmdOrCtrl+Alt+E"))?)
        .separator()
        .item(&item("print", "Print…", Some("CmdOrCtrl+P"))?)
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
        // The native item, so ⌘A also works in dialogs and panels; the
        // editor widens it over syntax hidden at the ends.
        .select_all()
        .item(&item("select_line", "Select Line", Some("CmdOrCtrl+L"))?)
        .item(&item("select_word", "Select Word", Some("CmdOrCtrl+D"))?)
        .separator()
        .item(&item("find", "Find…", Some("CmdOrCtrl+F"))?)
        .item(&item("find_next", "Find Next", Some("CmdOrCtrl+G"))?)
        .item(&item("find_previous", "Find Previous", Some("CmdOrCtrl+Shift+G"))?)
        .item(&item("replace", "Replace…", Some("CmdOrCtrl+Alt+F"))?)
        .item(&item("find_in_folder", "Find in Folder…", Some("CmdOrCtrl+Alt+Shift+F"))?)
        .separator()
        .item(&item("move_line_up", "Move Line Up", Some("Alt+Up"))?)
        .item(&item("move_line_down", "Move Line Down", Some("Alt+Down"))?)
        .item(&item("move_section_up", "Move Section Up", Some("CmdOrCtrl+Alt+Up"))?)
        .item(&item("move_section_down", "Move Section Down", Some("CmdOrCtrl+Alt+Down"))?)
        .separator()
        .item(&setting("toggle_pair_brackets", "Pair Brackets", None)?)
        .build()?;

    let mut headings = SubmenuBuilder::new(app, "Heading");
    for level in 1..=6 {
        headings = headings.item(&item(
            &format!("heading_{level}"),
            &format!("Heading {level}"),
            Some(&format!("CmdOrCtrl+{level}")),
        )?);
    }
    let headings = headings
        .item(&item("heading_0", "Paragraph", Some("CmdOrCtrl+0"))?)
        .separator()
        .item(&item("heading_up", "Increase Heading Level", Some("CmdOrCtrl+Alt+="))?)
        .item(&item("heading_down", "Decrease Heading Level", Some("CmdOrCtrl+Alt+-"))?)
        .build()?;

    let mut table = SubmenuBuilder::new(app, "Table");
    for (id, text) in ACTIONS {
        // The first of each kind.
        if ["row_above", "delete_rows", "row_up", "align_left", "merge", "select_row", "delete_table"].contains(id) {
            table = table.separator();
        }
        let accel = (*id == "source").then_some("CmdOrCtrl+Alt+T");
        table = table.item(&item(&format!("{TABLE}{id}"), text, accel)?);
    }
    let table = table.build()?;

    let format = SubmenuBuilder::new(app, "Format")
        .item(&item("bold", "Bold", Some("CmdOrCtrl+B"))?)
        .item(&item("italic", "Italic", Some("CmdOrCtrl+I"))?)
        .item(&item("strike", "Strikethrough", Some("CmdOrCtrl+Shift+X"))?)
        .item(&item("highlight", "Highlight", Some("CmdOrCtrl+Shift+H"))?)
        .item(&item("subscript", "Subscript", None)?)
        .item(&item("superscript", "Superscript", None)?)
        .item(&item("code", "Inline Code", Some("CmdOrCtrl+E"))?)
        .item(&item("math", "Inline Math", Some("CmdOrCtrl+M"))?)
        .item(&item("link", "Link", Some("CmdOrCtrl+K"))?)
        .separator()
        .item(&item("color", "Text Color…", Some("CmdOrCtrl+Shift+C"))?)
        .item(&item("clear_formatting", "Clear Formatting", Some("CmdOrCtrl+\\"))?)
        .separator()
        .item(&headings)
        .item(&item("quote", "Quote", Some("CmdOrCtrl+Shift+Q"))?)
        .item(&item("bullet_list", "Bulleted List", Some("CmdOrCtrl+Shift+]"))?)
        .item(&item("numbered_list", "Numbered List", Some("CmdOrCtrl+Shift+["))?)
        .item(&item("task_list", "Task List", Some("CmdOrCtrl+Alt+X"))?)
        .separator()
        .item(&table)
        .build()?;

    let window = SubmenuBuilder::new(app, "Window")
        .minimize()
        .item(&PredefinedMenuItem::fullscreen(app, None)?)
        .separator()
        .bring_all_to_front()
        .build()?;
    let help = SubmenuBuilder::new(app, "Help")
        .item(&item("help_guide", "Rin Guide", None)?)
        .item(&item("help_docs", "Documentation", None)?)
        .build()?;

    let insert = |name: &str, text: &str| item(&format!("insert:{name}"), text, None);
    let callouts = SubmenuBuilder::new(app, "Callout")
        .item(&insert("note", "Note")?)
        .item(&insert("tip", "Tip")?)
        .item(&insert("warning", "Warning")?)
        .item(&insert("important", "Important")?)
        .item(&insert("caution", "Caution")?)
        .build()?;
    let environments = SubmenuBuilder::new(app, "Environment")
        .item(&insert("theorem", "Theorem")?)
        .item(&insert("lemma", "Lemma")?)
        .item(&insert("definition", "Definition")?)
        .item(&insert("example", "Example")?)
        .item(&insert("proof", "Proof")?)
        .build()?;
    let insert_menu = SubmenuBuilder::new(app, "Insert")
        .item(&item("insert_image", "Image…", Some("CmdOrCtrl+Shift+I"))?)
        .item(&insert("table", "Table")?)
        .item(&insert("math", "Math Block")?)
        .item(&insert("code", "Code Block")?)
        .item(&item("insert_footnote", "Footnote", None)?)
        .separator()
        .item(&item("document_info", "Document Info", None)?)
        .separator()
        .item(&callouts)
        .item(&environments)
        .separator()
        .item(&insert("rule", "Horizontal Rule")?)
        .build()?;

    let appearance = SubmenuBuilder::new(app, "Appearance")
        .item(&setting("theme_system", "System", None)?)
        .item(&setting("theme_light", "Light", None)?)
        .item(&setting("theme_dark", "Dark", None)?)
        .separator()
        .item(&item("open_custom_css", "Custom CSS…", None)?)
        .build()?;
    let view = SubmenuBuilder::new(app, "View")
        .item(&setting("toggle_files", "Files", Some("CmdOrCtrl+Shift+F"))?)
        .item(&setting("toggle_outline", "Outline", Some("CmdOrCtrl+Shift+O"))?)
        .item(&setting("toggle_spellcheck", "Check Spelling", None)?)
        .item(&appearance)
        .separator()
        .item(&item("zoom_in", "Zoom In", Some("CmdOrCtrl+="))?)
        .item(&item("zoom_out", "Zoom Out", Some("CmdOrCtrl+-"))?)
        .item(&item("zoom_reset", "Actual Size", Some("CmdOrCtrl+Shift+0"))?)
        .build()?;

    Menu::with_items(app, &[&app_menu, &file, &edit, &format, &insert_menu, &view, &window, &help])
}

/// The menu a right click on a document (or folder) at `path` in the
/// Files panel shows.
pub fn file_menu<R: Runtime>(app: &AppHandle<R>, path: &str, document: bool) -> tauri::Result<Menu<R>> {
    let reveal = if cfg!(target_os = "macos") { "Show in Finder" } else { "Show in Folder" };
    let menu = Menu::new(app)?;
    if document {
        menu.append(&MenuItemBuilder::with_id(format!("{OPEN_IN_WINDOW}{path}"), "Open in New Window").build(app)?)?;
        menu.append(&MenuItemBuilder::with_id(format!("{RENAME}{path}"), "Rename…").build(app)?)?;
    } else {
        menu.append(&MenuItemBuilder::with_id(format!("{NEW_IN}{path}"), "New Document").build(app)?)?;
    }
    menu.append(&MenuItemBuilder::with_id(format!("{REVEAL}{path}"), reveal).build(app)?)?;
    Ok(menu)
}

/// The menu a right click in the document shows: the native clipboard
/// items, as in the Edit menu, then Add Source…, which opens the Sources
/// pane at a new declaration. In a table, those of its actions that `table`
/// lists come after, enabled if they apply there.
pub fn editor_menu<R: Runtime>(app: &AppHandle<R>, table: &[(String, bool)]) -> tauri::Result<Menu<R>> {
    let menu = Menu::with_items(
        app,
        &[
            &PredefinedMenuItem::cut(app, None)?,
            &PredefinedMenuItem::copy(app, None)?,
            &PredefinedMenuItem::paste(app, None)?,
            &PredefinedMenuItem::select_all(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItemBuilder::with_id("add_source", "Add Source…").build(app)?,
        ],
    )?;
    if !table.is_empty() {
        menu.append(&PredefinedMenuItem::separator(app)?)?;
    }
    for (id, applies) in table {
        if let Some((_, text)) = ACTIONS.iter().find(|a| a.0 == id) {
            menu.append(&MenuItemBuilder::with_id(format!("{TABLE}{id}"), text).enabled(*applies).build(app)?)?;
        }
    }
    Ok(menu)
}

fn open_recent<R: Runtime>(app: &AppHandle<R>, recent: &[String]) -> tauri::Result<Submenu<R>> {
    let mut menu = SubmenuBuilder::new(app, "Open Recent");
    for (i, label) in crate::recent::labels(recent).into_iter().enumerate() {
        menu = menu.item(&MenuItemBuilder::with_id(format!("{RECENT}{i}"), label).build(app)?);
    }
    if !recent.is_empty() {
        menu = menu.separator();
    }
    let clear = MenuItemBuilder::with_id(CLEAR_RECENT, "Clear Menu").enabled(!recent.is_empty()).build(app)?;
    menu.item(&clear).build()
}
