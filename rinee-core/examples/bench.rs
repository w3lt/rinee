//! Rough timing of parse and render on a large document:
//! `cargo run --release -p rinee-core --example bench`

use std::time::Instant;

fn main() {
    let section = |i: usize| {
        format!(
            "## Section {i}\n\nSome *text* with **bold**, `code`, $x_{i}$ and {{red}}color{{/}} [link](https://e.x).\n\n- item one\n- item two\n\n| a | b |\n|---|---|\n| {i} | 2 |\n\n"
        )
    };
    let doc: String = (0..800).map(section).collect();
    let n = 50;
    let t = Instant::now();
    let mut parsed = None;
    for _ in 0..n {
        parsed = Some(rinc::analyze(doc.as_str()));
    }
    let parse = t.elapsed() / n;
    let parsed = parsed.unwrap();
    let mid = doc.len() / 2;
    let t = Instant::now();
    for _ in 0..n {
        let _ = rinee_core::html::render(&doc, parsed.document(), mid..mid, &rinee_core::html::NoResources);
    }
    let render = t.elapsed() / n;
    println!("{} KB: parse {parse:?}, render {render:?}", doc.len() / 1024);
}
