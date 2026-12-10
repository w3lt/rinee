//! Timing of `rinc::analyze` on documents of several shapes:
//! `cargo run --release -p rinc --example analyze_bench`

use std::time::{Duration, Instant};

fn time(name: &str, doc: &str) {
    let runs = (40_000_000 / doc.len().max(1)).clamp(5, 200);
    let mut best = Duration::MAX;
    let mut all = Vec::with_capacity(runs);
    for _ in 0..runs {
        let t = Instant::now();
        let a = rinc::analyze(doc);
        let e = t.elapsed();
        std::hint::black_box(a);
        best = best.min(e);
        all.push(e);
    }
    all.sort();
    let median = all[all.len() / 2];
    println!("{name:<12} {:>6} KB  best {best:>10.2?}  median {median:>10.2?}", doc.len() / 1024);
}

fn main() {
    // Mixed prose, as `rinee-core/examples/bench.rs` writes it.
    let mixed: String = (0..800)
        .map(|i| {
            format!(
                "## Section {i}\n\nSome *text* with **bold**, `code`, $x_{i}$ and {{red}}color{{/}} [link](https://e.x).\n\n- item one\n- item two\n\n| a | b |\n|---|---|\n| {i} | 2 |\n\n"
            )
        })
        .collect();
    // Many scopes: formulas with brackets, citations, code and math
    // blocks, containers two deep.
    let sources: String = (0..200)
        .map(|i| format!("@source(s{i}, type=book, title=\"Title {i}\", year=2000,\n  authors=[@person(given=\"A\", family=\"B{i}\")])\n"))
        .collect();
    let body: String = (0..400)
        .map(|i| {
            format!(
                "::: theorem T{i} {{#thm-{i}}}\n::: note\nSee @cite(s{}), $f(x) = @sqrt(x^2 + (y_{i} - 1)^2)$ and `a{i}`.\n:::\n$$\n@sum_@(k=1)^n (a_k + [b_k, c_k))\n= 0\n$$\n```rust\nfn f() {{ {i} }}\n```\n:::\n\n",
                i % 200
            )
        })
        .collect();
    let scopes = format!("{sources}\n{body}@references()\n");
    // Long lines of delimiters that never close.
    let unmatched: String = (0..2000).map(|_| "a *b [c {red}d ~e ==f ^g ").collect::<String>() + "\n";
    let unmatched = unmatched.repeat(20);
    // One long paragraph of short lines.
    let paragraph: String = (0..20_000).map(|i| format!("word {i} and *more* words\n")).collect();
    time("mixed", &mixed);
    time("scopes", &scopes);
    time("unmatched", &unmatched);
    time("paragraph", &paragraph);
}
