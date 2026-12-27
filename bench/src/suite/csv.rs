//! Reading the data files a document draws from.

use std::collections::HashMap;
use std::sync::Arc;

use rinee_core::csv::{Snapshot, Source, Unread};

use super::count;
use crate::harness::{Bench, Outcome};
use crate::workload::{self, Workload};

/// The files a document names, on a disk that costs nothing.
pub struct Files {
    paths: Vec<String>,
    files: HashMap<String, Vec<u8>>,
    /// What a refresh replaces, held until it is done.
    old: Snapshot,
}

/// `Snapshot::read` of every file, as when a document opens; or, with the
/// last snapshot still `HELD`, when its window comes back to the front.
pub struct Read<const HELD: bool>;

fn read(paths: &[String], files: &HashMap<String, Vec<u8>>) -> Snapshot {
    let open = |path: &str, most: usize| {
        let file = files.get(path).ok_or(Unread::Missing)?;
        if file.len() > most { Err(Unread::TooLarge) } else { Ok(file.clone()) }
    };
    let paths = paths.iter().map(String::as_str);
    Snapshot::read(paths, &Snapshot::default(), 1, open, || true).unwrap_or_default()
}

impl<const HELD: bool> Bench for Read<HELD> {
    type Prepared = Files;
    type State = ();
    type Output = Vec<Option<Arc<Source>>>;

    fn prepare(_: &Workload, text: &str) -> Files {
        let named = workload::data_files(text);
        let paths: Vec<String> = named.iter().map(|(path, _)| (*path).to_owned()).collect();
        let files = named.into_iter().filter_map(|(path, file)| Some((path.to_owned(), file?.into()))).collect();
        let old = if HELD { read(&paths, &files) } else { Snapshot::default() };
        Files { paths, files, old }
    }

    fn setup(_: &Files) {}

    fn run(p: &Files, _: &mut ()) -> Self::Output {
        std::hint::black_box(&p.old);
        let snapshot = read(&p.paths, &p.files);
        p.paths.iter().map(|path| snapshot.get(path).cloned()).collect()
    }

    fn describe(out: &Self::Output) -> Outcome {
        let tables = out.iter().flatten().filter(|s| s.table.is_ok()).count();
        Outcome { ok: true, meta: vec![("files", count(out.len())), ("tables", count(tables))] }
    }
}
