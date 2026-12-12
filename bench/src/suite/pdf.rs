//! Exporting a document as PDF.

use rinc::Analysis;
use rinee_core::Diagnostic;
use rinee_core::pdf::{self, Exported, PdfResources};

use super::count;
use crate::harness::{Bench, Outcome};
use crate::workload::Workload;

/// `pdf::to_pdf_with`, its images served from the workload.
pub struct Export;

impl Bench for Export {
    type Prepared = (Analysis, Images);
    type State = ();
    type Output = Result<Exported, Vec<Diagnostic>>;

    fn prepare(w: &Workload, text: &str) -> (Analysis, Images) {
        (rinc::analyze(text), Images(w.images))
    }

    fn setup(_: &(Analysis, Images)) {}

    fn run((a, images): &(Analysis, Images), _: &mut ()) -> Self::Output {
        pdf::to_pdf_with(a, images)
    }

    fn describe(out: &Self::Output) -> Outcome {
        match out {
            Ok(e) => Outcome {
                ok: true,
                meta: vec![("pdf_bytes", count(e.pdf.len())), ("warnings", count(e.warnings.len()))],
            },
            Err(diagnostics) => Outcome { ok: false, meta: vec![("diagnostics", count(diagnostics.len()))] },
        }
    }
}

/// A workload's images, by URL.
pub struct Images(&'static [(&'static str, &'static [u8])]);

impl PdfResources for Images {
    fn image(&self, url: &str) -> Option<Vec<u8>> {
        self.0.iter().find(|(u, _)| *u == url).map(|(_, bytes)| bytes.to_vec())
    }
}
