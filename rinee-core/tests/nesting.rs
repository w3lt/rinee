//! Documents nested as deep as Rin allows, and far deeper, through the
//! parser, the diagnostics, the editor's HTML, formulas' SVG and the PDF.
//! Each runs on a thread with a stack no larger than it gets in the app:
//! 1 MiB for what the editor does, as WebAssembly has; 2 MiB for the PDF
//! and formulas' SVG of what `analyze` makes; and the backend's
//! [`STACK`](rinee_core::export::STACK) for the deepest frames the wire
//! admits, which the backend runs its requests on. A stack overflow aborts
//! the run.

use std::ops::Range;

use rinc::MAX_NESTING;
use rinc::math::{Mode, Standalone};
use rinee_core::html::{self, Resources};

/// Formulas drawn as the app draws them.
struct Svg;

impl Resources for Svg {
    fn math_svg(&self, math: &str, parsed: &rinc::math::Parsed, display: bool) -> Option<String> {
        let mode = if display { Mode::Display } else { Mode::Inline };
        rinee_core::math::to_svg(&Standalone { source: math.into(), mode, parsed: parsed.clone() }, None)
    }

    fn error_at(&self, _span: &Range<usize>) -> Option<String> {
        None
    }
}

/// Runs `f` on a thread with a stack of `bytes`.
fn on_stack(bytes: usize, f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new().stack_size(bytes).spawn(f).unwrap().join().unwrap();
}

const MIB: usize = 1 << 20;

/// Blocks `n` deep: quotes, bullets and numbers in turn, on one line.
fn blocks(n: usize, content: &str) -> String {
    (0..n).map(|k| ["> ", "- ", "1. "][k % 3]).collect::<String>() + content
}

/// `content` in `n` styles: colors, emphasis, strike and highlight in turn.
fn styles(n: usize, content: &str) -> String {
    let kinds = [("{red}", "{/}"), ("*", "*"), ("~~", "~~"), ("==", "==")];
    let open: String = (0..n).map(|k| kinds[k % 4].0).collect();
    let close: String = (0..n).rev().map(|k| kinds[k % 4].1).collect();
    format!("{open}{content}{close}")
}

/// A formula `n` deep: groups, brackets, factorials and roots in turn.
fn formula(n: usize) -> String {
    let kinds = [("@(", ")"), ("(", ")"), ("", "!"), ("@sqrt(", ")")];
    let open: String = (0..n).map(|k| kinds[k % 3].0).collect();
    let close: String = (0..n).rev().map(|k| kinds[k % 3].1).collect();
    format!("{open}x{close}")
}

/// Lists and calls `n` deep.
fn values(n: usize) -> String {
    format!("{}x{}", "[".repeat(n), "]".repeat(n))
}

/// Citations `n` deep, each in the text of the one around it.
fn citations(n: usize) -> String {
    format!("{}x{}", "@cite(a, note=@format(".repeat(n), "))".repeat(n))
}

/// What the editor does with `src`: parse it, check it, draw it.
fn edit(src: &str) -> Vec<rinee_core::Diagnostic> {
    let analysis = rinc::analyze(src);
    let doc = analysis.document();
    let diagnostics = rinee_core::diagnostics::check(&analysis);
    let blocks = html::render(src, doc, 0..0, &html::NoResources);
    assert!(!blocks.is_empty());
    diagnostics
}

/// A document with every kind of nesting as deep as allowed: it has no
/// errors, and makes a PDF.
fn deepest_allowed() -> String {
    let n = MAX_NESTING;
    format!(
        "@source(deep, type=book, title=@format({}), year=2020)\n\n{}\n\n$$\n{}\n$$\n\n@references()\n\n[^n0]: A note.\n",
        styles(n, "Title"),
        blocks(n, &styles(n, &format!("${}$ @cite(deep)[^n0]", formula(n)))),
        formula(n),
    )
}

#[test]
fn a_document_nested_as_deep_as_allowed_is_edited_and_exported() {
    on_stack(MIB, || {
        let src = deepest_allowed();
        let errors: Vec<_> = edit(&src).into_iter().filter(|d| d.is_error()).collect();
        assert_eq!(errors, []);
        let analysis = rinc::analyze(src.as_str());
        let doc = analysis.document();
        let _ = html::render(&src, doc, 0..0, &Svg);
    });
    on_stack(2 * MIB, || {
        let src = deepest_allowed();
        let exported = rinee_core::pdf::to_pdf(&rinc::analyze(src.as_str()));
        assert!(exported.is_ok_and(|e| e.pdf.starts_with(b"%PDF")));
        assert!(rinee_core::math::to_svg(&Standalone::parse(&formula(MAX_NESTING), Mode::Display), None).is_some());
    });
}

/// Documents nested `n` deep in one way each, and every way at once.
fn too_deep(n: usize) -> Vec<String> {
    vec![
        blocks(n, "x"),
        format!("{}x\n{}", "::: note\n".repeat(n), ":::\n".repeat(n)),
        styles(n, "x"),
        format!("${}$", formula(n)),
        format!("$$\n{}\n$$", formula(n)),
        format!("@source(a, type=book, title=\"A\", note={})\n\nx", values(n)),
        format!("@source(a, type=book, title=\"A\")\n\nx @cite(a, page={})", values(n)),
        format!("@source(a, type=book, title=\"A\")\n\nx {}", citations(n)),
        blocks(n, &styles(n, &format!("${}$", formula(n)))),
    ]
}

#[test]
fn documents_nested_too_deep_are_errors_in_the_editor_and_not_exported() {
    for n in [MAX_NESTING + 1, 10_000] {
        on_stack(MIB, move || {
            for src in too_deep(n) {
                let diagnostics = edit(&src);
                let nests = |d: &rinee_core::Diagnostic| {
                    d.is_error() && d.message.contains(&format!("at most {MAX_NESTING} deep"))
                };
                assert!(diagnostics.iter().any(nests), "{}: {diagnostics:?}", &src[..40.min(src.len())]);
                let analysis = rinc::analyze(src.as_str());
                let doc = analysis.document();
                let _ = html::render(&src, doc, 0..0, &Svg);
            }
        });
        on_stack(2 * MIB, move || {
            for src in too_deep(n) {
                assert!(rinee_core::pdf::to_pdf(&rinc::analyze(src.as_str())).is_err());
            }
            assert_eq!(rinee_core::math::to_svg(&Standalone::parse(&formula(n), Mode::Display), None), None);
        });
    }
}

/// The backend takes the deepest frames the wire admits, far deeper than
/// `analyze` nests, on the stack it runs requests on: it decodes, lowers,
/// exports and drops each.
#[test]
fn the_deepest_frames_export_on_the_backends_stack() {
    // A debug build needs 5 to 8 MiB of it, a release build far less.
    on_stack(rinee_core::export::STACK, || {
        for frame in rinc::wire::probe::deepest() {
            let analysis = rinc::Analysis::decode(&frame).expect("admitted");
            let _ = rinee_core::pdf::to_pdf(&analysis);
        }
    });
}
