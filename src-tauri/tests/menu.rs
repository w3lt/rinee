//! Builds the real menu bar. Native menus can only be made on the main
//! thread, so this test runs without the test harness (which runs tests on
//! other threads).

use std::collections::HashMap;

use tauri::menu::{MenuItemKind, Submenu};
use tauri::test::{MockRuntime, mock_builder, mock_context, noop_assets};

fn submenu(items: Vec<MenuItemKind<MockRuntime>>, name: &str) -> Submenu<MockRuntime> {
    items
        .into_iter()
        .find_map(|i| match i {
            MenuItemKind::Submenu(s) if s.text().unwrap() == name => Some(s),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no {name} menu"))
}

/// (id, label, enabled) of each item under File > Open Recent.
fn open_recent(app: &tauri::App<MockRuntime>, recent: &[String]) -> Vec<(String, String, bool)> {
    let menu = rinee_lib::menu::build(app.handle(), recent, &HashMap::new()).expect("menu");
    let file = submenu(menu.items().unwrap(), "File");
    submenu(file.items().unwrap(), "Open Recent")
        .items()
        .unwrap()
        .into_iter()
        .filter_map(|i| match i {
            MenuItemKind::MenuItem(m) => Some((m.id().0.clone(), m.text().unwrap(), m.is_enabled().unwrap())),
            _ => None,
        })
        .collect()
}

/// (id, checked) of every check item under `menu`, nested ones included.
fn checks(items: Vec<MenuItemKind<MockRuntime>>) -> Vec<(String, bool)> {
    items
        .into_iter()
        .flat_map(|i| match i {
            MenuItemKind::Check(c) => vec![(c.id().0.clone(), c.is_checked().unwrap())],
            MenuItemKind::Submenu(s) => checks(s.items().unwrap()),
            _ => Vec::new(),
        })
        .collect()
}

/// The ids of every plain item under `menu`, nested ones included.
fn ids(items: Vec<MenuItemKind<MockRuntime>>) -> Vec<String> {
    items
        .into_iter()
        .flat_map(|i| match i {
            MenuItemKind::MenuItem(m) => vec![m.id().0.clone()],
            MenuItemKind::Submenu(s) => ids(s.items().unwrap()),
            _ => Vec::new(),
        })
        .collect()
}

fn main() {
    let app = mock_builder().build(mock_context(noop_assets())).expect("mock app");

    let none = open_recent(&app, &[]);
    assert_eq!(none, [("clear_recent".to_owned(), "Clear Menu".to_owned(), false)]);

    let recent = ["/w/report/notes.md".to_owned(), "/w/plan/notes.md".to_owned(), "/w/idea.md".to_owned()];
    let items = open_recent(&app, &recent);
    let shown: Vec<(&str, &str, bool)> = items.iter().map(|(i, t, e)| (i.as_str(), t.as_str(), *e)).collect();
    assert_eq!(
        shown,
        [
            ("recent:0", "notes.md — report", true),
            ("recent:1", "notes.md — plan", true),
            ("recent:2", "idea.md", true),
            ("clear_recent", "Clear Menu", true),
        ]
    );

    // The app menu: About, then Check for Updates….
    let menu = rinee_lib::menu::build(app.handle(), &[], &HashMap::new()).expect("menu");
    let first = menu.items().unwrap().into_iter().next().and_then(|i| i.as_submenu().cloned()).expect("app menu");
    let items = first.items().unwrap();
    assert!(matches!(items[0], MenuItemKind::Predefined(_)), "About comes first");
    let check = items[1].as_menuitem().expect("Check for Updates…");
    assert_eq!((check.id().0.as_str(), check.text().unwrap().as_str()), ("check_for_updates", "Check for Updates…"));

    // Insert lists each block template exactly once.
    let menu = rinee_lib::menu::build(app.handle(), &[], &HashMap::new()).expect("menu");
    let mut inserts: Vec<String> = ids(submenu(menu.items().unwrap(), "Insert").items().unwrap())
        .into_iter()
        .filter_map(|id| id.strip_prefix("insert:").map(str::to_owned))
        .collect();
    let mut templates: Vec<String> = rinee_core::templates::names().map(str::to_owned).collect();
    inserts.sort();
    templates.sort();
    assert_eq!(inserts, templates);

    // Format > Table lists each of a table's actions exactly once.
    let format = submenu(menu.items().unwrap(), "Format");
    let table: Vec<String> = ids(submenu(format.items().unwrap(), "Table").items().unwrap());
    let actions: Vec<String> = rinee_core::table_edit::ops::ACTIONS.iter().map(|a| format!("table:{}", a.0)).collect();
    assert_eq!(table, actions);

    // Settings show as checked unless turned off; auto save starts off.
    let mut shown = checks(menu.items().unwrap());
    shown.sort();
    assert_eq!(
        shown,
        [
            ("theme_dark".to_owned(), false),
            ("theme_light".to_owned(), false),
            ("theme_system".to_owned(), true),
            ("toggle_auto_save".to_owned(), false),
            ("toggle_files".to_owned(), false),
            ("toggle_outline".to_owned(), false),
            ("toggle_pair_brackets".to_owned(), true),
            ("toggle_spellcheck".to_owned(), true)
        ]
    );
    let mut ids: Vec<String> = shown.into_iter().map(|(id, _)| id).collect();
    ids.sort();
    assert_eq!(ids, rinee_lib::menu::SETTINGS);
    let set = HashMap::from([("toggle_spellcheck".to_owned(), false), ("toggle_auto_save".to_owned(), true)]);
    let menu = rinee_lib::menu::build(app.handle(), &[], &set).expect("menu");
    let mut shown = checks(menu.items().unwrap());
    shown.sort();
    assert_eq!(
        shown,
        [
            ("theme_dark".to_owned(), false),
            ("theme_light".to_owned(), false),
            ("theme_system".to_owned(), true),
            ("toggle_auto_save".to_owned(), true),
            ("toggle_files".to_owned(), false),
            ("toggle_outline".to_owned(), false),
            ("toggle_pair_brackets".to_owned(), true),
            ("toggle_spellcheck".to_owned(), false)
        ]
    );
    // The Files panel's menu for a document, and for a folder.
    let items = |menu: tauri::menu::Menu<MockRuntime>| -> Vec<(String, String)> {
        menu.items()
            .unwrap()
            .into_iter()
            .filter_map(|i| match i {
                MenuItemKind::MenuItem(m) => Some((m.id().0.clone(), m.text().unwrap())),
                _ => None,
            })
            .collect()
    };
    let reveal = if cfg!(target_os = "macos") { "Show in Finder" } else { "Show in Folder" };
    let doc = items(rinee_lib::menu::file_menu(app.handle(), "/w/a b.md", true).expect("file menu"));
    assert_eq!(
        doc,
        [
            ("open_in_window:/w/a b.md".to_owned(), "Open in New Window".to_owned()),
            ("rename:/w/a b.md".to_owned(), "Rename…".to_owned()),
            ("reveal:/w/a b.md".to_owned(), reveal.to_owned())
        ]
    );
    let folder = items(rinee_lib::menu::file_menu(app.handle(), "/w/notes", false).expect("folder menu"));
    assert_eq!(
        folder,
        [("new_in:/w/notes".to_owned(), "New Document".to_owned()), ("reveal:/w/notes".to_owned(), reveal.to_owned())]
    );
    // The document's: the clipboard's native items, then Add Source….
    let editor = rinee_lib::menu::editor_menu(app.handle(), &[]).expect("editor menu").items().unwrap();
    let kinds: Vec<&str> = editor
        .iter()
        .map(|i| match i {
            MenuItemKind::Predefined(_) => "native",
            MenuItemKind::MenuItem(_) => "item",
            _ => "other",
        })
        .collect();
    assert_eq!(kinds, ["native", "native", "native", "native", "native", "item"]);
    let add = editor.last().and_then(|i| i.as_menuitem()).expect("Add Source…");
    assert_eq!((add.id().0.as_str(), add.text().unwrap().as_str()), ("add_source", "Add Source…"));
    // In a table its actions follow, those that don't apply disabled.
    let table = [("source".to_owned(), true), ("row_up".to_owned(), false), ("unknown".to_owned(), true)];
    let editor = rinee_lib::menu::editor_menu(app.handle(), &table).expect("editor menu").items().unwrap();
    let actions: Vec<(String, String, bool)> = editor[6..]
        .iter()
        .filter_map(|i| i.as_menuitem())
        .map(|m| (m.id().0.clone(), m.text().unwrap(), m.is_enabled().unwrap()))
        .collect();
    assert_eq!(
        actions,
        [
            ("table:source".to_owned(), "Edit Source".to_owned(), true),
            ("table:row_up".to_owned(), "Move Row Up".to_owned(), false)
        ]
    );
    println!("menu: ok");
}
