//! Language assistance at the caret.

use rinc::Analysis;
use rinla::{CaretError, Completion};

use super::{count, mid};
use crate::harness::{Bench, Outcome};
use crate::workload::Workload;

/// `rinla::complete` just after the text's last `@`, where a command is
/// being typed; in the middle of the text if it has none.
pub struct AtCaret;

impl Bench for AtCaret {
    type Prepared = (Analysis, usize);
    type State = ();
    type Output = Result<Option<Completion>, CaretError>;

    fn prepare(_: &Workload, text: &str) -> (Analysis, usize) {
        let caret = text.rfind('@').map_or_else(|| mid(text), |i| i + 1);
        (rinc::analyze(text), caret)
    }

    fn setup(_: &(Analysis, usize)) {}

    fn run((a, caret): &(Analysis, usize), _: &mut ()) -> Self::Output {
        rinla::complete(a, *caret)
    }

    fn describe(out: &Self::Output) -> Outcome {
        let items = match out {
            Ok(Some(c)) => c.items.len(),
            _ => 0,
        };
        Outcome { ok: out.is_ok(), meta: vec![("items", count(items))] }
    }
}
