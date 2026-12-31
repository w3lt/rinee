//! Golden outputs: what the document's meaning comes out as (numbers,
//! references, footnotes, citations, anchors, front-matter settings,
//! diagnostics), and for the named documents the editor's view and the
//! PDF's model too, compared with what was recorded under `golden/`.
//!
//! They were recorded from the code as it was before Rin's semantics
//! moved into rinc, so that the move is shown to change nothing. A change
//! that is meant to change an output records it again with
//! `RINEE_BLESS=1 cargo test -p rinee-core --test golden`, and the diff
//! shows what changed.

use std::fmt::Write;
use std::path::PathBuf;

mod common;

use common::{PIECES, Rng};
use rinee_core::rinc::Analysis;

/// Pieces of Rin that carry meaning, to write random documents from.
const SEMANTIC: &[&str] = &[
    "# ",
    "## ",
    "### ",
    "#### ",
    "\n",
    "\n\n",
    " ",
    "text",
    "Ünï",
    "{#a}",
    "{#b}",
    "{#a b}",
    "@ref(a)",
    "@ref(b)",
    "@ref(c)",
    "[^1]",
    "[^2]",
    "\n\n[^1]: ",
    "\n\n[^2]: ",
    "@cite(k)",
    "@cite(k; l, page=\"3\")",
    "@cite(z)",
    "@source(k, type=book, title=\"K\", year=2000)\n",
    "@source(l, type=article, title=\"L\", authors=[@person(given=\"A\", family=\"B\")])\n",
    "@references()\n",
    "\n@img(\"a.png\", caption=\"x\") {#c}\n",
    "\n\n@table(caption=\"Cap\") {#t}\n@header(a)\n@row(1)\n@end(table)\n\n",
    "\n\n@table()\n@header(a)\n@end(table)\n\n",
    "\n\n@math() {#e}\nx\n@end(math)\n\n",
    "\n\n@math()\ny\n@end(math)\n\n",
    "\n\n@callout(theorem) {#th}\nT\n@end(callout)\n\n",
    "\n\n@callout(proof)\nP\n@end(callout)\n\n",
    "\n\n@callout(note) {#n}\nN\n@end(callout)\n\n",
    "[link](#text)",
    "[link](#a)",
    "- ",
    "> ",
    "Term\n: ",
    "$x$",
    "$(x$",
];

/// The documents with names: the guide, the starters, the Insert menu's
/// templates and the corpus written for these tests.
fn named() -> Vec<(String, String)> {
    let mut docs = vec![("guide".to_owned(), rinee_core::GUIDE.to_owned())];
    for name in rinee_core::starters::names() {
        docs.push((format!("starter-{name}"), rinee_core::starters::starter(name).unwrap().to_owned()));
    }
    for name in rinee_core::templates::names() {
        docs.push((format!("template-{name}"), rinee_core::templates::template(name).unwrap().0));
    }
    let dir = root().join("corpus");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
    files.sort();
    for f in files {
        let name = f.file_stem().unwrap().to_string_lossy().into_owned();
        docs.push((name, std::fs::read_to_string(&f).unwrap()));
    }
    docs
}

/// Random documents: of the pieces `random_input` writes, and of pieces
/// that carry meaning.
fn random() -> Vec<String> {
    let mut r = Rng(0x1234_5678_9ABC_DEF1);
    let mut docs: Vec<String> = (0..60).map(|_| r.text()).collect();
    for _ in 0..300 {
        let n = 1 + r.below(40);
        docs.push((0..n).map(|_| SEMANTIC[r.below(SEMANTIC.len())]).collect());
    }
    // Some of each with numbered headings.
    for d in docs.iter_mut().skip(60).step_by(3) {
        d.insert_str(0, "---\nnumbering: true\n---\n");
    }
    docs.extend((0..40).map(|_| (0..20).map(|_| PIECES[r.below(PIECES.len())]).collect()));
    docs
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

/// The meaning of the analyzed document, one fact a line.
fn semantics(a: &Analysis) -> String {
    let doc = a.document();
    let mut out = String::new();
    let n = rinee_core::refs::numbering(a);
    let mut targets: Vec<_> = n.targets.iter().collect();
    targets.sort_by(|x, y| x.0.cmp(y.0));
    for (label, t) in targets {
        let _ = writeln!(out, "target {label:?}: {:?} heading={}", t.text, t.heading);
    }
    for (at, b) in &n.blocks {
        let _ = writeln!(out, "number @{at}: {b:?}");
    }
    let mut notes: Vec<_> = n.footnotes.iter().collect();
    notes.sort_by(|x, y| x.0.cmp(y.0));
    for (id, (num, text)) in notes {
        let _ = writeln!(out, "footnote {id:?}: {num} {text:?}");
    }
    let b = rinee_core::cite::bibliography(a);
    let mut cites: Vec<_> = b.citations.iter().collect();
    cites.sort();
    for (at, c) in cites {
        let _ = writeln!(out, "citation @{at}: {c:?}");
    }
    for e in &b.entries {
        let _ = writeln!(out, "entry {:?} {:?}: {:?}", e.id, e.label, e.text);
    }
    let mut anchors: Vec<String> = rinee_core::outline::anchor_names(a).into_iter().collect();
    anchors.sort();
    let index = a.semantics().anchor_index();
    for anchor in anchors {
        let _ = writeln!(out, "anchor {anchor:?} -> {:?}", index.get(&anchor).map(|x| x.at));
    }
    for x in a.semantics().anchors() {
        if let Some(id) = x.id() {
            let _ = writeln!(out, "heading id @{}: {id:?}", x.at);
        }
    }
    for e in rinee_core::outline::outline(doc, &n) {
        let _ = writeln!(out, "outline {} {:?} {:?} @{} @{}", e.level, e.number, e.title, e.start, e.text_start);
    }
    let settings = a.semantics().settings();
    let _ = writeln!(
        out,
        "settings toc={} numbering={} paper={:?} style={:?} fontsize={:?} font={:?} words={:?}",
        settings.toc,
        settings.numbering,
        settings.paper,
        settings.citation_style,
        settings.font_size.map(f32::to_bits),
        rinee_core::pdf::text_font(doc),
        rinee_core::locale::of(doc),
    );
    let _ = writeln!(out, "title {:?} file {:?}", rinee_core::outline::title(doc), rinee_core::outline::file_name(doc));
    let diagnostics = rinee_core::diagnostics::check(a);
    for d in &diagnostics {
        let _ = writeln!(out, "{:?} @{}..{}: {} | {:?}", d.severity, d.span.start, d.span.end, d.message, d.help);
    }
    for s in rinee_core::sources::listed(a, &diagnostics) {
        let _ = writeln!(
            out,
            "listed {:?} @{:?} cited={} {:?} {:?} {:?}",
            s.id, s.span, s.cited, s.declaration, s.entry, s.errors
        );
    }
    out
}

/// What the editor shows and the PDF's model, besides the meaning.
fn presented(a: &Analysis) -> String {
    let mut out = String::new();
    let view = rinee_core::html::render(a.text(), a.document(), 0..0, &rinee_core::html::NoResources);
    for v in view {
        let _ = writeln!(out, "view @{:?}: {}", v.span, v.html);
    }
    let _ = writeln!(out, "pdf {:#?}", rinee_core::pdf::lower(a));
    out
}

/// Compares `got` with the file `name` records, or records it.
fn compare(name: &str, got: &str) {
    let path = root().join(format!("{name}.txt"));
    if std::env::var_os("RINEE_BLESS").is_some() {
        std::fs::write(&path, got).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    if want != got {
        let line = want.lines().zip(got.lines()).position(|(w, g)| w != g).unwrap_or(0);
        let (w, g) = (want.lines().nth(line), got.lines().nth(line));
        panic!("{name}: line {} differs:\nwant {w:?}\ngot  {g:?}", line + 1);
    }
}

#[test]
fn named_documents_mean_and_show_as_recorded() {
    for (name, text) in named() {
        let a = rinee_core::rinc::analyze(text.as_str());
        compare(&name, &format!("{}{}", semantics(&a), presented(&a)));
    }
}

#[test]
fn random_documents_mean_as_recorded() {
    let mut out = String::new();
    for (k, text) in random().into_iter().enumerate() {
        let a = rinee_core::rinc::analyze(text.as_str());
        let _ = writeln!(out, "=== {k} {text:?}\n{}", semantics(&a));
    }
    compare("random", &out);
}

/// Every analysis rinc makes holds Rin's structural invariants: those a
/// decoded one is checked for.
#[test]
fn every_analysis_is_valid() {
    let texts = named().into_iter().map(|(_, t)| t).chain(random());
    for text in texts {
        let a = rinee_core::rinc::analyze(text.as_str());
        assert_eq!(a.validate(), Ok(()), "{text:?}");
    }
}

/// Every analysis rinc makes crosses the wire unchanged: encoded as a
/// frame, decoded, checked.
#[test]
fn every_analysis_crosses_the_wire() {
    let texts = named().into_iter().map(|(_, t)| t).chain(random());
    for text in texts {
        let a = rinee_core::rinc::analyze(text.as_str());
        assert_eq!(Analysis::decode(&a.encode()).as_ref(), Ok(&a), "{text:?}");
    }
}
