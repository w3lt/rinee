//! `cargo run -p rinee-core --example pdf -- input.rin output.pdf` writes a
//! Rin document as PDF, its images found beside it.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Images larger than this are not read, as in the app.
const MAX_IMAGE_BYTES: u64 = 25 * 1024 * 1024;

/// The local images of a document in a folder.
struct Images(PathBuf);

impl rinee_core::pdf::PdfResources for Images {
    /// A file in the folder, as the app reads one: no link is followed
    /// out of the folder, and no more than [`MAX_IMAGE_BYTES`] are read.
    fn image(&self, path: &str) -> Option<Vec<u8>> {
        let path = self.0.join(rinee_core::rin::own_image_path(path)?).canonicalize().ok()?;
        if !path.starts_with(&self.0) || !path.is_file() {
            return None;
        }
        let mut bytes = Vec::new();
        std::fs::File::open(path).ok()?.take(MAX_IMAGE_BYTES + 1).read_to_end(&mut bytes).ok()?;
        (bytes.len() as u64 <= MAX_IMAGE_BYTES).then_some(bytes)
    }
}

/// Prints `line` to stderr with its control characters, but for line
/// breaks and tabs, escaped: what a document or a file name holds can't
/// drive the terminal.
fn report(line: &str) {
    let shown: String = line
        .chars()
        .map(|c| if c.is_control() && c != '\n' && c != '\t' { c.escape_default().to_string() } else { c.to_string() })
        .collect();
    eprintln!("{shown}");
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
            report(&format!("cannot read {input}: {e}"));
            return ExitCode::FAILURE;
        }
    };
    let folder = Path::new(input).parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let images = match folder.canonicalize() {
        Ok(folder) => Images(folder),
        Err(e) => {
            report(&format!("cannot read {}: {e}", folder.display()));
            return ExitCode::FAILURE;
        }
    };
    let describe = |d| report(&format!("{input}: {}", rinee_core::diagnostics::describe(&source, d)));
    let pdf = match rinee_core::pdf::to_pdf_with(&rinc::analyze(source.as_str()), &images) {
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
        report(&format!("cannot write {output}: {e}"));
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
