//! The website's Rin examples are right: every ```` ```rin ```` block in
//! its pages, and every `.rin` file its own pages show, is checked as a
//! whole document, and any error or warning fails the test, naming the
//! file and line. A block that shows an error on purpose, or a fragment
//! that can't stand alone, is fenced ```` ```rin nocheck ````.

use std::fs;
use std::path::{Path, PathBuf};

use rinee_core::diagnostics::{self, line_of};
use rinee_core::rinc;

/// A Rin example and the line of its file it starts on, counted from 1.
#[derive(Debug, PartialEq)]
struct Example {
    line: usize,
    src: String,
}

/// The website's sources, which hold its pages and their examples.
fn website() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../website/src")
}

/// The Markdown pages and Rin files under `dir`, in a stable order.
fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            files(&path, out);
        } else if matches!(path.extension().and_then(|e| e.to_str()), Some("md" | "mdx" | "rin")) {
            out.push(path);
        }
    }
}

/// The opening fence of a code block, if `line` (its indentation removed)
/// is one: its backticks and its info string.
fn fence(line: &str) -> Option<(usize, &str)> {
    let ticks = line.len() - line.trim_start_matches('`').len();
    (ticks >= 3).then(|| (ticks, line[ticks..].trim()))
}

/// The ```` ```rin ```` blocks of a Markdown page, but those marked
/// `nocheck`. Other code blocks are skipped whole, so a Rin fence shown
/// inside one isn't taken for an example.
fn examples(page: &str) -> Vec<Example> {
    let mut out = Vec::new();
    let mut lines = page.lines().enumerate();
    while let Some((i, line)) = lines.next() {
        let body = line.trim_start();
        let Some((ticks, info)) = fence(body) else { continue };
        let indent = &line[..line.len() - body.len()];
        let mut words = info.split_whitespace();
        let checked = words.next() == Some("rin") && !words.any(|w| w == "nocheck");
        let mut src = String::new();
        for (_, line) in lines.by_ref() {
            let line = line.strip_prefix(indent).unwrap_or(line);
            if fence(line.trim_start()).is_some_and(|(n, info)| n >= ticks && info.is_empty()) {
                break;
            }
            src.push_str(line);
            src.push('\n');
        }
        if checked {
            out.push(Example { line: i + 2, src });
        }
    }
    out
}

#[test]
fn every_rin_example_on_the_website_is_clean() {
    let root = website();
    let mut paths = Vec::new();
    files(&root, &mut paths);
    let mut checked = 0;
    let mut problems = Vec::new();
    for path in paths {
        let text = fs::read_to_string(&path).unwrap();
        let found = if path.extension().is_some_and(|e| e == "rin") {
            vec![Example { line: 1, src: text }]
        } else {
            examples(&text)
        };
        let name = path.strip_prefix(&root).unwrap().display().to_string();
        for example in found {
            checked += 1;
            for d in diagnostics::check(&rinc::analyze(example.src.as_str())) {
                let line = example.line + line_of(&example.src, d.span.start) - 1;
                problems.push(format!("website/src/{name}:{line}: {d}"));
            }
        }
    }
    // Guards against the pages moving, or the scan finding nothing.
    assert!(checked >= 20, "only {checked} examples found under {}", root.display());
    assert!(problems.is_empty(), "{} problems in the website's examples:\n{}", problems.len(), problems.join("\n"));
}

#[test]
fn examples_are_the_rin_blocks_not_marked_nocheck() {
    let page = "Text\n\n```rin\n# One\n```\n\n```rin nocheck\n@oops\n```\n\n```rust\nfn f() {}\n```\n\n\
                ````md\n```rin\nshown, not run\n```\n````\n\n  ```rin title=\"x.rin\"\n  *two*\n  ```\n";
    assert_eq!(
        examples(page),
        [Example { line: 4, src: "# One\n".to_owned() }, Example { line: 22, src: "*two*\n".to_owned() }]
    );
}
