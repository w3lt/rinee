//! Drawing a document as the editor shows it.

use std::sync::Arc;

use rinc::Analysis;
use rinee_core::html::{self, NoResources, ViewBlock};

use super::{count, mid};
use crate::harness::{Bench, Outcome};
use crate::workload::Workload;

/// `html::render` of an analyzed document, the caret in its middle.
pub struct Render;

impl Bench for Render {
    type Prepared = (Analysis, usize);
    type State = ();
    type Output = Vec<ViewBlock>;

    fn prepare(_: &Workload, text: &str) -> (Analysis, usize) {
        (rinc::analyze(text), mid(text))
    }

    fn setup(_: &(Analysis, usize)) {}

    fn run((a, caret): &(Analysis, usize), _: &mut ()) -> Vec<ViewBlock> {
        html::render(a.text(), a.document(), *caret..*caret, &NoResources)
    }

    fn describe(blocks: &Vec<ViewBlock>) -> Outcome {
        Outcome { ok: true, meta: drawn(blocks) }
    }
}

/// Opening a document: analyzing it, then drawing it, the caret at its start.
pub struct Open;

impl Bench for Open {
    type Prepared = Arc<str>;
    type State = ();
    type Output = (Analysis, Vec<ViewBlock>);

    fn prepare(_: &Workload, text: &str) -> Arc<str> {
        Arc::from(text)
    }

    fn setup(_: &Arc<str>) {}

    fn run(text: &Arc<str>, _: &mut ()) -> (Analysis, Vec<ViewBlock>) {
        let a = rinc::analyze(Arc::clone(text));
        let blocks = html::render(a.text(), a.document(), 0..0, &NoResources);
        (a, blocks)
    }

    fn describe((_, blocks): &(Analysis, Vec<ViewBlock>)) -> Outcome {
        Outcome { ok: true, meta: drawn(blocks) }
    }
}

/// How many blocks were drawn, and how much HTML.
pub fn drawn(blocks: &[ViewBlock]) -> Vec<(&'static str, u64)> {
    vec![("blocks", count(blocks.len())), ("html_bytes", count(blocks.iter().map(|b| b.html.len()).sum()))]
}
