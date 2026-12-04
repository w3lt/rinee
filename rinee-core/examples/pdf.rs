//! `cargo run -p rinee-core --example pdf -- input.rin output.pdf` writes a
//! Rin document as PDF, its images found beside it.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// The local images of a document in a folder.
struct Images(PathBuf);

impl rinee_core::pdf::PdfResources for Images {
    fn image(&self, url: &str) -> Result<Vec<u8>, rinee_core::pdf::Unread> {
        std::fs::read(self.0.join(rinee_core::rin::local_path(url))).map_err(|_| rinee_core::pdf::Unread::Missing)
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, output] = args.as_slice() else {
        eprintln!("usage: pdf <input.rin> <output.pdf>");
        return ExitCode::from(2);
    };
    let source = match std::fs::read_to_string(input) {
        Ok(s) => s.replace("\r\n", "\n"),
        Err(e) => {
            eprintln!("cannot read {input}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let images = Images(Path::new(input).parent().unwrap_or(Path::new("")).to_path_buf());
    let describe = |d| eprintln!("{input}: {}", rinee_core::diagnostics::describe(&source, d));
    let pdf = match rinee_core::pdf::to_pdf_with(&rinee_core::parse(&source), &images) {
        Ok(exported) => {
            exported.warnings.iter().for_each(describe);
            exported.pdf
        }
        Err(diagnostics) => {
            diagnostics.iter().for_each(describe);
            return ExitCode::FAILURE;
        }
    };
    if let Err(e) = std::fs::write(output, pdf) {
        eprintln!("cannot write {output}: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
