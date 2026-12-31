//! The benchmarks, and the cases they make with their workloads. Only
//! this module uses rinee's crates, and only through their public calls.

mod complete;
mod csv;
mod edit;
mod parse;
mod pdf;
mod render;
mod tables;

use std::io::{self, Write};

use crate::harness::{self, Bench, Mode};
use crate::workload::{
    CSV_BROKEN, CSV_CELLS, CSV_MISSING, CSV_TYPICAL, DATA_TABLE, DATA_TABLE_FULL, FIGURES, LARGE, MIXED, MIXED_SCALING,
    NESTING, PARAGRAPH, SCOPES, UNMATCHED, Workload,
};

/// What a benchmark measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// One function.
    Micro,
    /// A meaningful operation, possibly across components.
    Operation,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Micro => "microbenchmark",
            Kind::Operation => "operation",
        }
    }
}

/// A benchmark and the workloads it runs on.
pub struct Entry {
    pub name: &'static str,
    pub kind: Kind,
    pub workloads: &'static [&'static Workload],
    /// [`harness::child`] for the benchmark.
    pub child: fn(&Workload, usize, Mode, &mut dyn Write) -> io::Result<()>,
}

pub const fn entry<B: Bench>(name: &'static str, kind: Kind, workloads: &'static [&'static Workload]) -> Entry {
    Entry { name, kind, workloads, child: harness::child::<B> }
}

/// Every benchmark, in report order.
pub static ENTRIES: &[Entry] = &[
    entry::<parse::Analyze>(
        "parse/analyze",
        Kind::Micro,
        &[&MIXED, &MIXED_SCALING, &LARGE, &SCOPES, &UNMATCHED, &PARAGRAPH, &NESTING],
    ),
    entry::<render::Render>("render/html", Kind::Micro, &[&MIXED, &SCOPES]),
    entry::<complete::AtCaret>("complete/at-caret", Kind::Micro, &[&SCOPES, &FIGURES]),
    entry::<render::Open>("open", Kind::Operation, &[&MIXED, &LARGE, &MIXED_SCALING]),
    entry::<edit::Keystroke>("keystroke", Kind::Operation, &[&MIXED, &LARGE]),
    entry::<pdf::Export>("export/pdf", Kind::Operation, &[&MIXED, &SCOPES, &FIGURES]),
    entry::<csv::Read<false>>("csv/read", Kind::Operation, &[&CSV_TYPICAL, &CSV_CELLS, &CSV_MISSING, &CSV_BROKEN]),
    entry::<csv::Read<true>>("csv/refresh", Kind::Operation, &[&CSV_TYPICAL, &CSV_CELLS]),
    entry::<tables::Html>("render/data-table", Kind::Micro, &[&DATA_TABLE, &DATA_TABLE_FULL]),
    entry::<tables::Export>("export/data-table", Kind::Operation, &[&DATA_TABLE, &DATA_TABLE_FULL]),
];

/// A benchmark on one workload at one scale.
pub struct Case {
    /// `benchmark/workload@scale`
    pub id: String,
    pub entry: &'static Entry,
    pub workload: &'static Workload,
    pub scale: usize,
}

/// Every case, in report order: scales ascending within a workload.
pub fn cases() -> Vec<Case> {
    let mut all = Vec::new();
    for entry in ENTRIES {
        for &workload in entry.workloads {
            for &scale in workload.scales {
                let id = format!("{}/{}@{scale}", entry.name, workload.name);
                all.push(Case { id, entry, workload, scale });
            }
        }
    }
    all
}

pub fn find(id: &str) -> Option<Case> {
    cases().into_iter().find(|c| c.id == id)
}

/// The first character boundary at or after the middle of `text`.
fn mid(text: &str) -> usize {
    (text.len() / 2..=text.len()).find(|&i| text.is_char_boundary(i)).unwrap_or(text.len())
}

fn count(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{ChildReport, OutcomeKind};
    use std::collections::HashSet;

    fn run_case(id: &str) -> ChildReport {
        let case = find(id).unwrap_or_else(|| panic!("no case {id}"));
        let mut out = Vec::new();
        (case.entry.child)(case.workload, case.scale, Mode::Measure { k: 1, samples: 1 }, &mut out).unwrap();
        ChildReport::parse(std::str::from_utf8(&out).unwrap()).unwrap()
    }

    fn meta<'a>(r: &'a ChildReport, field: &str) -> &'a [u64] {
        &r.meta.iter().find(|(f, _)| f == field).unwrap_or_else(|| panic!("no {field}")).1
    }

    #[test]
    fn ids_are_unique_and_named_after_their_parts() {
        let ids: Vec<String> = cases().into_iter().map(|c| c.id).collect();
        assert_eq!(ids.iter().collect::<HashSet<_>>().len(), ids.len());
        assert!(ids.contains(&"parse/analyze/mixed@40".to_string()));
        assert!(ids.contains(&"open/mixed-scaling@1600".to_string()));
    }

    #[test]
    fn both_kinds_are_present() {
        assert!(ENTRIES.iter().any(|e| e.kind == Kind::Micro));
        assert!(ENTRIES.iter().any(|e| e.kind == Kind::Operation));
    }

    #[test]
    fn every_case_runs_once() {
        for c in cases() {
            let mut out = Vec::new();
            (c.entry.child)(c.workload, c.scale, Mode::Measure { k: 1, samples: 1 }, &mut out).unwrap();
            ChildReport::parse(std::str::from_utf8(&out).unwrap()).unwrap_or_else(|e| panic!("{}: {e}", c.id));
        }
    }

    #[test]
    fn analyze_describes_the_document() {
        let r = run_case("parse/analyze/mixed@40");
        assert_eq!(r.outcome, OutcomeKind::Ok);
        assert!(meta(&r, "blocks")[0] >= 40 * 4);
    }

    #[test]
    fn every_completion_case_is_at_a_place_in_rin() {
        for c in cases().into_iter().filter(|c| c.entry.name == "complete/at-caret") {
            let r = run_case(&c.id);
            assert_eq!(r.outcome, OutcomeKind::Ok, "{}", c.id);
            assert!(meta(&r, "items")[0] > 0, "{}", c.id);
        }
    }

    #[test]
    fn figures_export_draws_the_images() {
        let r = run_case("export/pdf/figures@1");
        assert_eq!(r.outcome, OutcomeKind::Ok);
        assert!(meta(&r, "pdf_bytes")[0] > 100_000);
    }

    #[test]
    fn data_files_are_read_or_not_as_each_workload_says() {
        for (id, files, tables) in [
            ("csv/read/csv-typical@1", 3, 3),
            ("csv/read/csv-empty-cells@1", 13, 13),
            ("csv/refresh/csv-empty-cells@1", 13, 13),
            ("csv/read/csv-missing@1", 256, 0),
            ("csv/read/csv-broken@1", 256, 0),
        ] {
            let r = run_case(id);
            assert_eq!((meta(&r, "files")[0], meta(&r, "tables")[0]), (files, tables), "{id}");
        }
    }

    #[test]
    fn the_tables_of_files_are_drawn() {
        for id in
            ["render/data-table/data-table@1", "render/data-table/data-table-full@1", "export/data-table/data-table@1"]
        {
            assert_eq!(run_case(id).outcome, OutcomeKind::Ok, "{id}");
        }
    }

    #[test]
    fn keystroke_inserts_one_character_each_execution() {
        let r = run_case("keystroke/mixed@40");
        assert_eq!(r.outcome, OutcomeKind::Ok);
        assert_eq!(meta(&r, "text_bytes"), [(MIXED.generate)(40).len() as u64 + 1]);
    }

    #[test]
    fn mid_is_a_char_boundary() {
        assert_eq!(mid("éa"), 2);
        assert_eq!(mid(""), 0);
    }
}
