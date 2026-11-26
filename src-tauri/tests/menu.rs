//! Builds the real menu bar. Native menus can only be made on the main
//! thread, so this test runs without the test harness (which runs tests on
//! other threads).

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
    let menu = rinee_lib::menu::build(app.handle(), recent).expect("menu");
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

    // Insert lists each block template exactly once.
    let menu = rinee_lib::menu::build(app.handle(), &[]).expect("menu");
    let mut inserts: Vec<String> = ids(submenu(menu.items().unwrap(), "Insert").items().unwrap())
        .into_iter()
        .map(|id| id.strip_prefix("insert:").expect("an insert: id").to_owned())
        .collect();
    let mut templates: Vec<String> = rinee_core::templates::names().map(str::to_owned).collect();
    inserts.sort();
    templates.sort();
    assert_eq!(inserts, templates);
    println!("menu: ok");
}
