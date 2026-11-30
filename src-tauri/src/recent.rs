//! Recently opened and saved documents, newest first.

use std::fs;
use std::path::Path;

use crate::files::write_atomic;

const FILE: &str = "recent.json";

/// How many documents File > Open Recent lists.
pub const MAX: usize = 10;

/// `list` with `path` moved (or added) to the front.
pub fn add(mut list: Vec<String>, path: &str) -> Vec<String> {
    list.retain(|p| p != path);
    list.insert(0, path.to_owned());
    list.truncate(MAX);
    list
}

/// The saved list, without documents that no longer exist.
pub fn load(dir: &Path) -> Vec<String> {
    let Ok(bytes) = fs::read(dir.join(FILE)) else { return Vec::new() };
    let list: Vec<String> = serde_json::from_slice(&bytes).unwrap_or_default();
    list.into_iter().filter(|p| Path::new(p).is_file()).take(MAX).collect()
}

pub fn save(dir: &Path, list: &[String]) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    let json = serde_json::to_vec(list).map_err(|e| e.to_string())?;
    write_atomic(&dir.join(FILE), &json)
}

/// How a document shows in the menu: its file name, with the folder it is
/// in when another listed document has the same name.
pub fn labels(list: &[String]) -> Vec<String> {
    let name = |p: &str| Path::new(p).file_name().map_or_else(|| p.to_owned(), |n| n.to_string_lossy().into_owned());
    list.iter()
        .map(|p| {
            let n = name(p);
            let clash = list.iter().filter(|q| name(q) == n).count() > 1;
            match Path::new(p).parent().and_then(Path::file_name).filter(|_| clash) {
                Some(dir) => format!("{n} — {}", dir.to_string_lossy()),
                None => n,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_first_without_duplicates() {
        let list = add(add(add(Vec::new(), "/a.rin"), "/b.rin"), "/a.rin");
        assert_eq!(list, ["/a.rin", "/b.rin"]);
        let many = (0..15).fold(Vec::new(), |l, i| add(l, &format!("/{i}.rin")));
        assert_eq!(many.len(), MAX);
        assert_eq!(many[0], "/14.rin");
    }

    #[test]
    fn round_trips_and_forgets_missing_files() {
        let dir = std::env::temp_dir().join(format!("rinee-recent-{}", std::process::id()));
        let doc = dir.join("doc.rin");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&doc, "x").unwrap();
        let doc = doc.to_string_lossy().into_owned();
        save(&dir, &[doc.clone(), "/no/such/file.rin".into()]).unwrap();
        assert_eq!(load(&dir), [doc]);
        fs::remove_dir_all(&dir).unwrap();
        assert!(load(&dir).is_empty());
    }

    #[test]
    fn same_names_show_their_folder() {
        let list = ["/w/report/notes.rin".to_owned(), "/w/plan/notes.rin".to_owned(), "/w/idea.rin".to_owned()];
        assert_eq!(labels(&list), ["notes.rin — report", "notes.rin — plan", "idea.rin"]);
    }
}
