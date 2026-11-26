//! A copy of unsaved work, kept while a document has unsaved changes, so a
//! crash or a forced quit loses at most the last few seconds.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::files::write_atomic;

const FILE: &str = "recovery.json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recovery {
    /// The document's file, if it was ever saved.
    pub path: Option<String>,
    pub text: String,
}

pub fn save(dir: &Path, recovery: &Recovery) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    let json = serde_json::to_vec(recovery).map_err(|e| e.to_string())?;
    write_atomic(&dir.join(FILE), &json)
}

/// The saved copy, if any (it stays until cleared).
pub fn load(dir: &Path) -> Option<Recovery> {
    let bytes = fs::read(dir.join(FILE)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub fn clear(dir: &Path) {
    let _ = fs::remove_file(dir.join(FILE));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_loads_and_clears() {
        let dir = std::env::temp_dir().join(format!("rinee-recovery-{}", std::process::id()));
        assert_eq!(load(&dir), None);
        let r = Recovery { path: Some("/docs/a.md".into()), text: "# Draft\n".into() };
        save(&dir, &r).unwrap();
        assert_eq!(load(&dir), Some(r));
        let untitled = Recovery { path: None, text: "x".into() };
        save(&dir, &untitled).unwrap();
        assert_eq!(load(&dir), Some(untitled));
        clear(&dir);
        assert_eq!(load(&dir), None);
        fs::write(dir.join(FILE), "not json").unwrap();
        assert_eq!(load(&dir), None);
        fs::remove_dir_all(dir).ok();
    }
}
