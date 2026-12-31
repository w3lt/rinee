//! Drawing the tables of CSV files.

use std::collections::HashMap;

use rinc::Analysis;
use rinc::ast::BlockKind;
use rinee_core::Diagnostic;
use rinee_core::csv::{self, Unread};
use rinee_core::pdf::{self, Exported, PdfResources};
use rinee_core::tables;

use super::count;
use crate::harness::{Bench, Outcome};
use crate::workload::{self, Workload};

/// A document with a table for each file of a workload.
fn document(files: &[(&str, Option<&str>)]) -> Analysis {
    let tables: String = files.iter().map(|(path, _)| format!("@table(\"{path}\")\n\n")).collect();
    rinc::analyze(tables)
}

/// `tables::html` of every table, their files already read.
pub struct Html;

impl Bench for Html {
    type Prepared = (Analysis, Vec<Result<csv::Table, Unread>>);
    type State = ();
    type Output = Vec<Option<String>>;

    fn prepare(_: &Workload, text: &str) -> Self::Prepared {
        let files = workload::data_files(text);
        let read = |file: Option<&str>| csv::parse(file.ok_or(Unread::Missing)?.as_bytes()).map_err(Unread::Malformed);
        (document(&files), files.iter().map(|(_, file)| read(*file)).collect())
    }

    fn setup(_: &Self::Prepared) {}

    fn run((a, files): &Self::Prepared, _: &mut ()) -> Self::Output {
        let tables = a.document().blocks.iter().filter_map(|b| match &b.kind {
            BlockKind::Table(t) => Some((t, t.file()?)),
            _ => None,
        });
        tables.zip(files).map(|((t, file), data)| Some(tables::html(t, file, data).ok()?.html)).collect()
    }

    fn describe(out: &Self::Output) -> Outcome {
        let bytes = out.iter().flatten().map(String::len).sum();
        let tables = out.iter().flatten().count();
        Outcome { ok: tables == out.len(), meta: vec![("tables", count(tables)), ("html_bytes", count(bytes))] }
    }
}

/// `pdf::to_pdf_with` of the same document, reading its files too.
pub struct Export;

/// A workload's files, by path.
pub struct Files(HashMap<String, Vec<u8>>);

impl PdfResources for Files {
    fn data(&self, path: &str, _: usize) -> Result<Vec<u8>, Unread> {
        self.0.get(path).cloned().ok_or(Unread::Missing)
    }
}

impl Bench for Export {
    type Prepared = (Analysis, Files);
    type State = ();
    type Output = Result<Exported, Vec<Diagnostic>>;

    fn prepare(_: &Workload, text: &str) -> (Analysis, Files) {
        let files = workload::data_files(text);
        let held = files.iter().filter_map(|(path, file)| Some(((*path).to_owned(), (*file)?.into()))).collect();
        (document(&files), Files(held))
    }

    fn setup(_: &(Analysis, Files)) {}

    fn run((a, files): &(Analysis, Files), _: &mut ()) -> Self::Output {
        pdf::to_pdf_with(a, files)
    }

    fn describe(out: &Self::Output) -> Outcome {
        super::pdf::Export::describe(out)
    }
}
