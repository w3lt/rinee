//! A copy of unsaved work, kept for each window while its document has
//! unsaved changes, so a crash or a forced quit loses at most the last few
//! seconds.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::files::write_atomic;

/// The copy for the window labelled `window`.
fn file(window: &str) -> String {
    format!("recovery-{window}.json")
}

/// Where a version keeping one copy for the app kept it; the main window
/// takes it over.
const OLD_FILE: &str = "recovery.json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recovery {
    /// The document's file, if it was ever saved.
    pub path: Option<String>,
    pub text: String,
}

pub fn save(dir: &Path, window: &str, recovery: &Recovery) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    let json = serde_json::to_vec(recovery).map_err(|e| e.to_string())?;
    write_atomic(&dir.join(file(window)), &json)
}

/// The window's saved copy, if any (it stays until cleared).
pub fn load(dir: &Path, window: &str) -> Option<Recovery> {
    let read = |name: &str| serde_json::from_slice(&fs::read(dir.join(name)).ok()?).ok();
    read(&file(window)).or_else(|| if window == "main" { read(OLD_FILE) } else { None })
}

pub fn clear(dir: &Path, window: &str) {
    let _ = fs::remove_file(dir.join(file(window)));
    if window == "main" {
        let _ = fs::remove_file(dir.join(OLD_FILE));
    }
}

/// The labels of the other document windows that left a copy behind, which
/// the app reopens at launch so their work can be restored.
pub fn others(dir: &Path) -> Vec<String> {
    let mut labels: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some(e.file_name().to_str()?.strip_prefix("recovery-")?.strip_suffix(".json")?.to_owned()))
        .filter(|l| l.strip_prefix("doc-").is_some_and(|n| n.parse::<u32>().is_ok()))
        .collect();
    labels.sort_by_key(|l| (l.len(), l.clone()));
    labels
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_loads_and_clears() {
        let dir = std::env::temp_dir().join(format!("rinee-recovery-{}", std::process::id()));
        assert_eq!(load(&dir, "main"), None);
        let r = Recovery { path: Some("/docs/a.rin".into()), text: "# Draft\n".into() };
        save(&dir, "main", &r).unwrap();
        assert_eq!(load(&dir, "main"), Some(r.clone()));
        // Each window keeps its own.
        let untitled = Recovery { path: None, text: "x".into() };
        save(&dir, "w2", &untitled).unwrap();
        assert_eq!((load(&dir, "main"), load(&dir, "w2")), (Some(r), Some(untitled)));
        clear(&dir, "main");
        assert_eq!(load(&dir, "main"), None);
        assert!(load(&dir, "w2").is_some());
        fs::write(dir.join(file("main")), "not json").unwrap();
        assert_eq!(load(&dir, "main"), None);
        // A copy from before windows had their own is the main window's.
        fs::remove_file(dir.join(file("main"))).unwrap();
        fs::write(dir.join(OLD_FILE), r#"{"path":null,"text":"old"}"#).unwrap();
        assert_eq!(load(&dir, "main").map(|r| r.text), Some("old".into()));
        assert_eq!(load(&dir, "w2").map(|r| r.text), Some("x".into()));
        clear(&dir, "main");
        assert!(!dir.join(OLD_FILE).exists());
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn lists_the_other_windows_with_copies() {
        let dir = std::env::temp_dir().join(format!("rinee-recovery-others-{}", std::process::id()));
        assert!(others(&dir).is_empty());
        let r = Recovery { path: None, text: "x".into() };
        for window in ["main", "doc-10", "doc-2", "doc-x", "w2"] {
            save(&dir, window, &r).unwrap();
        }
        fs::write(dir.join("recent.json"), "[]").unwrap();
        assert_eq!(others(&dir), ["doc-2", "doc-10"]);
        clear(&dir, "doc-2");
        assert_eq!(others(&dir), ["doc-10"]);
        fs::remove_dir_all(dir).ok();
    }
}
