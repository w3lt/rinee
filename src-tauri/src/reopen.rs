//! The documents Restart to Update closed, one per window, which the next
//! launch opens again.

use std::fs;
use std::path::{Path, PathBuf};

use crate::files::write_atomic;

const FILE: &str = "reopen.json";

/// Remembers the documents `closed`, by the label of their window, in the
/// order of the windows: `main`, then `doc-2`, `doc-3`…
pub fn save(dir: &Path, mut closed: Vec<(String, String)>) -> Result<(), String> {
    closed.sort_by_key(|(window, _)| order(window));
    let paths: Vec<String> = closed.into_iter().map(|(_, path)| path).collect();
    fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    let json = serde_json::to_vec(&paths).map_err(|e| e.to_string())?;
    write_atomic(&dir.join(FILE), &json)
}

/// Where the window labelled `window` comes among document windows.
fn order(window: &str) -> u32 {
    if window == "main" { 0 } else { window.strip_prefix("doc-").and_then(|n| n.parse().ok()).unwrap_or(u32::MAX) }
}

/// The documents to open again, in their order, once (the list goes):
/// without those `open` already (by any spelling of their path), those
/// listed twice, and those no longer there.
pub fn take(dir: &Path, open: &[String]) -> Vec<String> {
    let file = dir.join(FILE);
    let listed: Vec<String> = fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let _ = fs::remove_file(&file);
    let mut seen: Vec<PathBuf> = open.iter().filter_map(|p| fs::canonicalize(p).ok()).collect();
    listed
        .into_iter()
        .filter(|p| {
            let Ok(found) = fs::canonicalize(p) else { return false };
            let new = found.is_file() && !seen.contains(&found);
            seen.push(found);
            new
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reopens_the_documents_once() {
        let dir = std::env::temp_dir().join(format!("rinee-reopen-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let doc = |name: &str| {
            let path = dir.join(name);
            fs::write(&path, "# Hi\n").unwrap();
            path.to_string_lossy().into_owned()
        };
        let (a, b, c) = (doc("a.rin"), doc("b.rin"), doc("c.rin"));
        let gone = dir.join("gone.rin").to_string_lossy().into_owned();
        assert!(take(&dir, &[]).is_empty());
        let closed = [("doc-10", &a), ("doc-3", &gone), ("main", &a), ("doc-2", &b), ("doc-4", &c)];
        save(&dir, closed.map(|(w, p)| (w.to_owned(), p.clone())).to_vec()).unwrap();
        // One already open (a recovery copy's, say), by another spelling of
        // its path, isn't opened again; nor is one since deleted, nor one
        // listed twice.
        let b_again = dir.join(".").join("b.rin").to_string_lossy().into_owned();
        assert_eq!(take(&dir, &[b_again]), [a, c]);
        // Once.
        assert!(take(&dir, &[]).is_empty());
        fs::remove_dir_all(dir).ok();
    }
}
