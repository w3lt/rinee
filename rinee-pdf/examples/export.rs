//! Exports a rinee Markdown file to PDF, or to Word when the output ends
//! in `.docx`: `cargo run -p rinee-pdf --example export -- in.md out.pdf`

use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, input, output] = args.as_slice() else {
        eprintln!("usage: export <input.md> <output.pdf>");
        std::process::exit(2);
    };
    let markdown = std::fs::read_to_string(input).expect("cannot read input");
    let root = Path::new(input).parent().unwrap_or(Path::new("."));
    let compiler = rinee_pdf::Compiler::new();
    if output.ends_with(".docx") {
        std::fs::write(output, compiler.markdown_to_docx(&markdown, root)).expect("cannot write output");
        return;
    }
    match compiler.markdown_to_pdf(&markdown, root) {
        Ok(pdf) => {
            for w in &pdf.warnings {
                eprintln!("{w}");
            }
            std::fs::write(output, pdf.bytes).expect("cannot write output");
        }
        Err(errors) => {
            for e in &errors {
                eprintln!("{e}");
            }
            std::process::exit(1);
        }
    }
}
