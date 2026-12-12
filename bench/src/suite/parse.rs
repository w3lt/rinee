//! Parsing a document.

use std::sync::Arc;

use rinc::Analysis;

use super::count;
use crate::harness::{Bench, Outcome};
use crate::workload::Workload;

/// `rinc::analyze` on the whole text.
pub struct Analyze;

impl Bench for Analyze {
    type Prepared = Arc<str>;
    type State = ();
    type Output = Analysis;

    fn prepare(_: &Workload, text: &str) -> Arc<str> {
        Arc::from(text)
    }

    fn setup(_: &Arc<str>) {}

    fn run(text: &Arc<str>, _: &mut ()) -> Analysis {
        rinc::analyze(Arc::clone(text))
    }

    fn describe(a: &Analysis) -> Outcome {
        Outcome {
            ok: true,
            meta: vec![("blocks", count(a.document().blocks.len())), ("diagnostics", count(a.diagnostics().len()))],
        }
    }
}
