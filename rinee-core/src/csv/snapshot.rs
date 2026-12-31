//! One reading of the data files a document draws from. What draws a file
//! takes it from here and never opens it, so everything drawn from one
//! path shows one version of its file, read once. Two paths may lead to one
//! file, through a link: they are read, counted and drawn apart (see
//! [`name`]).
//!
//! The document's budgets, [`MAX_SOURCES`] files and [`MAX_SOURCE_BYTES`]
//! of them, are spent in the order the document names its files. One that
//! doesn't fit is an error, and a later one may still fit. A file is
//! charged what was read of it, whether or not it is a table.

use std::collections::HashMap;
use std::sync::Arc;

use rinc::Diagnostic;
use rinc::ast::{self, BlockKind, Document, Span, TableContent, each_block};

use super::limits::{MAX_BYTES, MAX_SOURCE_BYTES, MAX_SOURCES};
use super::{Table, parse, thousands};
use crate::diagnostics::data_is_readable as readable;

/// Why a data file gives no table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unread {
    /// It isn't there, or isn't a file rinee may read.
    Missing,
    /// It is larger than it may be.
    TooLarge,
    /// It kept changing while it was read: another program is saving it.
    Changing,
    /// The document names more than [`MAX_SOURCES`] files before it.
    TooMany,
    /// It doesn't fit in what the files before it leave of
    /// [`MAX_SOURCE_BYTES`].
    PastBudget,
    /// It isn't a table: what is wrong, as [`parse`] says it.
    Malformed(String),
}

impl Unread {
    /// The error of the file `path`, named at `span`.
    pub fn diagnostic(&self, path: &str, span: Span) -> Diagnostic {
        let (message, help) = match self {
            Unread::Missing => {
                (format!("can't read the file `{path}`"), "put the file at that path, relative to the document")
            }
            Unread::TooLarge => {
                (format!("`{path}` is larger than 4 MiB, the most rinee reads"), "draw from a smaller file")
            }
            Unread::Changing => {
                (format!("`{path}` is being saved by another program"), "come back to rinee's window once it is saved")
            }
            Unread::TooMany => (
                format!(
                    "a document draws from at most {} data files, and `{path}` is past them",
                    thousands(MAX_SOURCES)
                ),
                "draw from fewer files",
            ),
            Unread::PastBudget => (
                format!("`{path}` doesn't fit in the 32 MiB a document's data files may take in all"),
                "draw from fewer or smaller files",
            ),
            Unread::Malformed(why) => return Diagnostic::error(span, format!("in `{path}`, {why}")),
        };
        Diagnostic::error(span, message).help(help)
    }
}

/// A data file, as read.
#[derive(Debug)]
pub struct Source {
    /// Which reading this is: the number of the request it was for.
    pub version: u64,
    pub table: Result<Table, Unread>,
    /// How many bytes were read.
    bytes: usize,
}

/// The files a document draws from, by [`name`].
#[derive(Clone, Debug, Default)]
pub struct Snapshot(HashMap<String, Arc<Source>>);

impl Snapshot {
    /// Reads the files `paths` names, in the document's order, as version
    /// `version`. Those `kept` holds are shared and not read again.
    /// `open` gives a file's bytes, if there are no more than it is told,
    /// and is only asked for CSV files in the document's folder.
    ///
    /// Before each file `go_on` is asked whether the snapshot is still
    /// wanted: if not, there is none.
    pub fn read<'p>(
        paths: impl IntoIterator<Item = &'p str>,
        kept: &Snapshot,
        version: u64,
        open: impl Fn(&str, usize) -> Result<Vec<u8>, Unread>,
        go_on: impl Fn() -> bool,
    ) -> Option<Snapshot> {
        let mut sources = HashMap::new();
        let mut left = MAX_SOURCE_BYTES;
        for path in paths {
            let name = name(path);
            if sources.contains_key(&name) {
                continue;
            }
            if !go_on() {
                return None;
            }
            let failed = |why| Arc::new(Source { version, table: Err(why), bytes: 0 });
            // One past a budget before may fit now, and one that was being
            // saved may be whole.
            let again = |s: &Source| matches!(s.table, Err(Unread::TooMany | Unread::PastBudget | Unread::Changing));
            let source = match kept.0.get(&name).filter(|s| !again(s)) {
                _ if sources.len() >= MAX_SOURCES => failed(Unread::TooMany),
                // Not read again: it may have changed since.
                Some(source) if source.bytes > left => failed(Unread::PastBudget),
                Some(source) => source.clone(),
                None => Arc::new(Source::read(&name, version, left, &open)),
            };
            left -= source.bytes;
            sources.insert(name, source);
        }
        Some(Snapshot(sources))
    }

    /// The file `path` names, if the snapshot was asked for it.
    pub fn get(&self, path: &str) -> Option<&Arc<Source>> {
        self.0.get(&name(path))
    }
}

impl Source {
    /// The file `name`, of no more than `left` bytes.
    fn read(name: &str, version: u64, left: usize, open: impl Fn(&str, usize) -> Result<Vec<u8>, Unread>) -> Source {
        let most = left.min(MAX_BYTES);
        let read = if readable(name) { open(name, most) } else { Err(Unread::Missing) };
        let (bytes, table) = match read {
            Ok(data) if data.len() <= most => (data.len(), parse(&data).map_err(Unread::Malformed)),
            Ok(_) | Err(Unread::TooLarge) => {
                (0, Err(if most < MAX_BYTES { Unread::PastBudget } else { Unread::TooLarge }))
            }
            Err(why) => (0, Err(why)),
        };
        Source { version, table, bytes }
    }
}

/// What a file is known by: its path without the parts that go nowhere,
/// so that `./data/a.csv` and `data//a.csv` are one. Paths that differ
/// otherwise are different files, even if they lead to one. A path that
/// may not be read is known as it is: `/a.csv` isn't `a.csv`.
pub fn name(path: &str) -> String {
    if !readable(path) {
        return path.to_owned();
    }
    path.split('/').filter(|part| !part.is_empty() && *part != ".").collect::<Vec<_>>().join("/")
}

/// The data files `doc` draws from: the paths a chart or a table may read,
/// each file once, in the document's order.
pub fn paths(doc: &Document) -> Vec<String> {
    let (mut out, mut seen) = (Vec::new(), std::collections::HashSet::new());
    each_block(&doc.blocks, &mut |b| {
        let path = match &b.kind {
            BlockKind::Chart(c) => &c.path,
            BlockKind::Table(ast::Table { content: TableContent::File(file), .. }) => &file.path,
            _ => return,
        };
        if readable(path) && seen.insert(name(path)) {
            out.push(path.clone());
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Files by name, noting each opening.
    #[derive(Default)]
    struct Disk {
        files: HashMap<String, Vec<u8>>,
        opened: RefCell<Vec<String>>,
    }

    impl Disk {
        fn of(files: &[(&str, &str)]) -> Disk {
            let files = files.iter().map(|(n, text)| ((*n).to_owned(), text.as_bytes().to_vec())).collect();
            Disk { files, opened: RefCell::default() }
        }

        fn read(&self, paths: &[&str], kept: &Snapshot, version: u64) -> Snapshot {
            Snapshot::read(paths.iter().copied(), kept, version, |p, most| self.open(p, most), || true).unwrap()
        }

        fn open(&self, path: &str, most: usize) -> Result<Vec<u8>, Unread> {
            self.opened.borrow_mut().push(path.to_owned());
            let data = self.files.get(path).ok_or(Unread::Missing)?;
            if data.len() > most { Err(Unread::TooLarge) } else { Ok(data.clone()) }
        }

        fn opened(&self) -> Vec<String> {
            self.opened.take()
        }
    }

    fn error(s: &Snapshot, path: &str) -> Unread {
        s.get(path).unwrap_or_else(|| panic!("{path} wasn't asked for")).table.clone().unwrap_err()
    }

    /// A table's file of `bytes` bytes.
    fn sized(bytes: usize) -> Vec<u8> {
        let mut file = b"a\n".to_vec();
        file.resize(bytes, b'x');
        file
    }

    #[test]
    fn each_file_is_read_once_however_its_path_is_spelled() {
        let disk = Disk::of(&[("data/a.csv", "a\n1\n"), ("b.csv", "b\n2\n")]);
        let s = disk.read(&["data/a.csv", "./data/a.csv", "b.csv", "data//./a.csv"], &Snapshot::default(), 7);
        assert_eq!(disk.opened(), ["data/a.csv", "b.csv"]);
        for path in ["data/a.csv", "./data/a.csv"] {
            assert_eq!(s.get(path).unwrap().table.as_ref().unwrap().cell(0, 0), "1");
            assert_eq!(s.get(path).unwrap().version, 7);
        }
        assert!(s.get("c.csv").is_none(), "not asked for");
        // Case makes another file: some systems tell them apart.
        assert_eq!(name("Data/a.csv"), "Data/a.csv");
    }

    #[test]
    fn a_file_that_fails_leaves_the_others() {
        let disk = Disk::of(&[("a.csv", "a\n1\n"), ("bad.csv", "a,b\n1\n")]);
        let s = disk.read(&["gone.csv", "bad.csv", "a.csv"], &Snapshot::default(), 1);
        assert_eq!(error(&s, "gone.csv"), Unread::Missing);
        assert_eq!(error(&s, "bad.csv"), Unread::Malformed("row 2 has 1 field; the header has 2".into()));
        assert!(s.get("a.csv").unwrap().table.is_ok());
    }

    /// Whoever asks, only a CSV file in the document's folder is opened.
    #[test]
    fn a_path_a_document_may_not_read_isnt_opened() {
        let disk = Disk::of(&[]);
        let outside = ["../a.csv", "/etc/a.csv", "C:a.csv", "notes.txt", "", "https://e.x/a.csv", "a/../../b.csv"];
        let s = disk.read(&outside, &Snapshot::default(), 1);
        assert!(disk.opened().is_empty());
        assert!(outside.iter().all(|path| error(&s, path) == Unread::Missing));
    }

    #[test]
    fn kept_files_are_shared_and_keep_their_version() {
        let mut disk = Disk::of(&[("a.csv", "a\n1\n"), ("b.csv", "b\n2\n")]);
        let first = disk.read(&["a.csv", "gone.csv"], &Snapshot::default(), 1);
        disk.opened();
        disk.files.insert("a.csv".into(), b"a\n9\n".to_vec());
        let second = disk.read(&["b.csv", "a.csv", "gone.csv"], &first, 2);
        assert_eq!(disk.opened(), ["b.csv"], "one that failed is kept as its error");
        assert!(Arc::ptr_eq(first.get("a.csv").unwrap(), second.get("a.csv").unwrap()));
        assert_eq!(second.get("b.csv").unwrap().version, 2);
        // One no longer named is let go; named again, it is read again.
        let third = disk.read(&["b.csv"], &second, 3);
        assert!(third.get("a.csv").is_none());
        let fourth = disk.read(&["a.csv", "b.csv"], &third, 4);
        let a = fourth.get("a.csv").unwrap();
        assert_eq!((a.version, a.table.as_ref().unwrap().cell(0, 0)), (4, "9"));
    }

    #[test]
    fn a_file_that_was_being_saved_is_read_at_the_next_request() {
        let disk = Disk::of(&[("a.csv", "a\n1\n"), ("b.csv", "b\n2\n")]);
        let saving = |_: &str, _| Err(Unread::Changing);
        let first = Snapshot::read(["a.csv"], &Snapshot::default(), 1, saving, || true).unwrap();
        assert_eq!(error(&first, "a.csv"), Unread::Changing);
        let second = disk.read(&["a.csv", "b.csv"], &first, 2);
        assert_eq!((second.get("a.csv").unwrap().version, disk.opened().len()), (2, 2));
        assert!(second.get("a.csv").unwrap().table.is_ok());
    }

    #[test]
    fn a_document_draws_from_at_most_so_many_files_missing_ones_too() {
        let mut disk = Disk::of(&[("last.csv", "a\n1\n")]);
        let names: Vec<String> = (0..MAX_SOURCES).map(|i| format!("{i}.csv")).collect();
        let mut paths: Vec<&str> = names.iter().map(String::as_str).collect();
        paths.push("last.csv");
        let s = disk.read(&paths, &Snapshot::default(), 1);
        assert_eq!(disk.opened().len(), MAX_SOURCES, "the one past them isn't opened");
        assert_eq!(error(&s, "last.csv"), Unread::TooMany);
        assert_eq!(error(&s, "255.csv"), Unread::Missing);
        // With one fewer before it, it is read.
        disk.files.insert("1.csv".into(), b"a\n".to_vec());
        let s = disk.read(&paths[1..], &s, 2);
        assert_eq!(disk.opened(), ["last.csv"]);
        assert!(s.get("last.csv").unwrap().table.is_ok());
    }

    #[test]
    fn a_documents_files_share_a_budget_of_bytes_spent_in_order() {
        let mut disk = Disk::default();
        let eight = MAX_SOURCE_BYTES / MAX_BYTES;
        for i in 0..eight {
            disk.files.insert(format!("{i}.csv"), sized(MAX_BYTES));
        }
        disk.files.insert("one.csv".into(), sized(3));
        disk.files.insert("broken.csv".into(), vec![0xff; MAX_BYTES]);
        let names: Vec<String> = (0..eight).map(|i| format!("{i}.csv")).collect();
        let full: Vec<&str> = names.iter().map(String::as_str).collect();
        // Exactly full.
        let s = disk.read(&full, &Snapshot::default(), 1);
        assert!(full.iter().all(|p| s.get(p).unwrap().table.is_ok()));
        // Three bytes first: the last large one no longer fits, kept or not.
        let mut paths = vec!["one.csv"];
        paths.extend(&full);
        paths.push("one.csv");
        for kept in [&Snapshot::default(), &s] {
            let s = disk.read(&paths, kept, 2);
            assert_eq!(error(&s, "7.csv"), Unread::PastBudget);
            assert!(s.get("one.csv").unwrap().table.is_ok() && s.get("6.csv").unwrap().table.is_ok());
        }
        // One after it that fits is still read, and a broken one isn't free.
        let mut paths = vec!["broken.csv"];
        paths.extend(&full);
        paths.push("one.csv");
        let s = disk.read(&paths, &Snapshot::default(), 3);
        assert_eq!(error(&s, "7.csv"), Unread::PastBudget);
        assert_eq!(error(&s, "one.csv"), Unread::PastBudget, "nothing is left");
        assert!(matches!(error(&s, "broken.csv"), Unread::Malformed(_)));
        // One past a budget is tried again when there is room.
        let s = disk.read(&full, &s, 4);
        assert!(s.get("7.csv").unwrap().table.is_ok());
        assert_eq!((s.get("7.csv").unwrap().version, s.get("6.csv").unwrap().version), (4, 3));
    }

    /// It may have changed since, and an edit shows nothing new of a file.
    #[test]
    fn a_kept_file_past_the_budget_isnt_read_again() {
        let mut disk = Disk::default();
        let names: Vec<String> = (0..MAX_SOURCE_BYTES / MAX_BYTES).map(|i| format!("{i}.csv")).collect();
        for name in &names {
            disk.files.insert(name.clone(), sized(MAX_BYTES));
        }
        disk.files.insert("one.csv".into(), sized(3));
        let mut paths: Vec<&str> = names.iter().map(String::as_str).collect();
        let s = disk.read(&paths, &Snapshot::default(), 1);
        disk.opened();
        let last = paths[paths.len() - 1];
        disk.files.insert(last.to_owned(), sized(3));
        paths.insert(0, "one.csv");
        let s = disk.read(&paths, &s, 2);
        assert_eq!(disk.opened(), ["one.csv"]);
        assert_eq!(error(&s, last), Unread::PastBudget);
    }

    #[test]
    fn a_file_over_its_own_limit_is_too_large_and_takes_nothing() {
        let mut disk = Disk::of(&[("a.csv", "a\n1\n")]);
        disk.files.insert("big.csv".into(), sized(MAX_BYTES + 1));
        let s = disk.read(&["big.csv", "a.csv"], &Snapshot::default(), 1);
        assert_eq!(error(&s, "big.csv"), Unread::TooLarge);
        assert_eq!(s.get("big.csv").unwrap().bytes, 0);
    }

    #[test]
    fn a_reading_no_longer_wanted_stops_at_its_next_file() {
        let disk = Disk::of(&[("a.csv", "a\n"), ("b.csv", "b\n")]);
        let open = |p: &str, most: usize| disk.open(p, most);
        let wanted = || disk.opened.borrow().is_empty();
        assert!(Snapshot::read(["a.csv", "b.csv"], &Snapshot::default(), 1, open, wanted).is_none());
        assert_eq!(disk.opened(), ["a.csv"]);
    }

    #[test]
    fn a_documents_files_are_named_once_in_order() {
        let chart = |path: &str| format!("@chart(\"{path}\", x=\"m\")\n@scatter(\"v\")\n@end(chart)\n\n");
        let src = format!(
            "{}@callout(note)\n{}@end(callout)\n\n{}{}{}",
            chart("b.csv"),
            chart("a.csv"),
            chart("./b.csv"),
            chart("../out.csv"),
            chart("c.txt")
        );
        assert_eq!(paths(rinc::analyze(src.as_str()).document()), ["b.csv", "a.csv"]);
        let tables = "@table(\"b.csv\")\n\n@table()\n@header(a)\n@end(table)\n\n@table(\"t.csv\", columns=[\"x\"])\n\n";
        let src = format!("{}{tables}{}", chart("a.csv"), chart("./t.csv"));
        assert_eq!(paths(rinc::analyze(src.as_str()).document()), ["a.csv", "b.csv", "t.csv"]);
        // A path being typed names no file until it is whole.
        let whole = "data/sales.csv";
        for n in 0..whole.len() {
            let src = chart(&whole[..n]);
            assert!(paths(rinc::analyze(src.as_str()).document()).is_empty(), "{src}");
        }
    }
}
