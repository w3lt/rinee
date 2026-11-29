//! `cargo run -p rinee-core --example pdf -- input.md output.pdf` writes a
//! Rin document as PDF.

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, output] = args.as_slice() else {
        eprintln!("usage: pdf <input.md> <output.pdf>");
        return ExitCode::from(2);
    };
    let source = match std::fs::read_to_string(input) {
        Ok(s) => s.replace("\r\n", "\n"),
        Err(e) => {
            eprintln!("cannot read {input}: {e}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(e) = std::fs::write(output, rinee_core::pdf::to_pdf(&rinee_core::parse(&source))) {
        eprintln!("cannot write {output}: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
