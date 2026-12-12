//! Find in Folder: the lines of the documents under a folder that hold
//! some text.

use std::ops::ControlFlow;
use std::path::Path;

use serde::Serialize;

use crate::files;

/// One line found.
#[derive(Debug, PartialEq, Serialize)]
pub struct Hit {
    pub path: String,
    /// Counting from 1.
    pub line: usize,
    /// The line, cut to about `SHOWN` characters around the text found.
    pub text: String,
}

/// The most hits returned, and the most from one document.
const MOST: usize = 300;
const MOST_IN_ONE: usize = 30;
/// About how much of a long line is shown.
const SHOWN: usize = 120;
/// Documents larger than this are passed over.
const LARGEST: u64 = 8 << 20;

/// The lines of the documents under `dir` (as Quick Open lists them) that
/// hold `query`, case ignored; nearer documents first, lines in order.
pub fn search(dir: &Path, query: &str) -> Vec<Hit> {
    let query = query.trim();
    if query.is_empty() {
        return Vec::new();
    }
    let q = query.to_lowercase();
    let mut hits = Vec::new();
    files::each_file_under(dir, 5000, &|ext| ext == "rin", &mut |path, folder, name| {
        // Opened from its folder, never by its path, and read no further
        // than the largest searched.
        let read = folder.file(name, false).and_then(|f| files::read_at_most(f, LARGEST));
        let Some(text) = read.ok().flatten().and_then(|b| String::from_utf8(b).ok()) else {
            return ControlFlow::Continue(());
        };
        let found = text.lines().enumerate().filter_map(|(i, line)| {
            let at = line.to_lowercase().find(&q)?;
            Some(Hit { path: path.to_string_lossy().into_owned(), line: i + 1, text: around(line, at) })
        });
        for hit in found.take(MOST_IN_ONE) {
            hits.push(hit);
            if hits.len() == MOST {
                return ControlFlow::Break(());
            }
        }
        ControlFlow::Continue(())
    });
    hits
}

/// `line` trimmed, and cut to show the text near byte `at` of its
/// lowercase form (whose length may differ: counted in characters).
fn around(line: &str, at: usize) -> String {
    let lower_chars_before = line.to_lowercase()[..at].chars().count();
    let chars: Vec<char> = line.chars().collect();
    let at = lower_chars_before.min(chars.len());
    let start = at.saturating_sub(SHOWN / 3);
    let end = (start + SHOWN).min(chars.len());
    let mut out: String = chars[start..end].iter().collect::<String>().trim().to_owned();
    if start > 0 {
        out.insert(0, '…');
    }
    if end < chars.len() {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_lines_in_documents_below() {
        let d = std::env::temp_dir().join(format!("rinee-search-{}", std::process::id()));
        let write = |f: &str, s: &str| {
            let p = d.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, s).unwrap();
        };
        write("a.rin", "# Budget\n\nThe budget is set.\nNothing here.");
        write("x/b.rin", "  Over BUDGET  ");
        write("x/notes.txt", "budget");
        let found: Vec<(String, usize, String)> = search(&d, " budget ")
            .into_iter()
            .map(|h| {
                let rel = Path::new(&h.path).strip_prefix(&d).unwrap().to_string_lossy().replace('\\', "/");
                (rel, h.line, h.text)
            })
            .collect();
        let want = [("a.rin", 1, "# Budget"), ("a.rin", 3, "The budget is set."), ("x/b.rin", 1, "Over BUDGET")];
        assert_eq!(found, want.map(|(p, l, t)| (p.to_owned(), l, t.to_owned())));
        assert!(search(&d, "  ").is_empty());
        std::fs::remove_dir_all(d).ok();
    }

    #[cfg(unix)]
    #[test]
    fn reads_no_fifo_and_no_document_out_of_the_folder() {
        use crate::beneath::tests::{mkfifo, temp_dir, within};
        let (d, outside) = (temp_dir("search-odd"), temp_dir("search-odd-outside"));
        std::fs::write(d.join("a.rin"), "budget inside").unwrap();
        std::fs::write(outside.join("private.rin"), "budget outside").unwrap();
        std::os::unix::fs::symlink(outside.join("private.rin"), d.join("peek.rin")).unwrap();
        std::os::unix::fs::symlink(&outside, d.join("shared")).unwrap();
        mkfifo(&d.join("pipe.rin"));
        let fifo = d.join("pipe.rin");
        let found = within(&fifo, move || search(&d, "budget"));
        assert_eq!(found.iter().map(|h| h.text.as_str()).collect::<Vec<_>>(), ["budget inside"]);
        std::fs::remove_dir_all(fifo.parent().unwrap()).ok();
        std::fs::remove_dir_all(outside).ok();
    }

    #[test]
    fn long_lines_are_cut_around_the_text() {
        let line = format!("{}needle{}", "a".repeat(200), "b".repeat(200));
        let shown = around(&line, 200);
        assert!(shown.starts_with('…') && shown.ends_with('…'), "{shown}");
        assert!(shown.contains("needle"));
        assert_eq!(shown.chars().count(), SHOWN + 2);
        // A lowercase form longer than the line: İ lowercases to two characters.
        assert_eq!(around("İİ x", "i̇i̇ ".len()), "İİ x");
    }
}
