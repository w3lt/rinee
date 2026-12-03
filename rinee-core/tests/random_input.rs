//! Random Markdown-like text through the parser, every export and the
//! editing commands: none may panic (in the editor a panic ends the
//! window) or leave the selection inside a character. A fixed seed keeps
//! runs repeatable; each failure found this way has its own test too.

use rinee_core::buffer::{Buffer, Selection};
use rinee_core::edit as e;

mod common;

use common::{PIECES, Rng};

#[test]
fn random_text_parses_draws_and_exports() {
    let mut r = Rng(0x9E37_79B9_7F4A_7C15);
    for _ in 0..3000 {
        let s = r.text();
        let analysis = rinc::analyze(s.as_str());
        let doc = analysis.document();
        let (a, b) = (r.at(&s), r.at(&s));
        let _ = rinee_core::html::render(&s, doc, a.min(b)..a.max(b), &rinee_core::html::NoResources);
    }
}

#[test]
fn random_edits_keep_the_selection_on_characters() {
    let mut r = Rng(0x2545_F491_4F6C_DD1D);
    for _ in 0..3000 {
        let mut buf = Buffer::new(r.text());
        for _ in 0..8 {
            let (a, b) = (r.at(buf.text()), r.at(buf.text()));
            buf.set_selection(Selection::new(a, if r.below(2) == 0 { a } else { b }));
            let before = (buf.text().to_owned(), buf.selection());
            let analysis = rinc::analyze(buf.text());
            let doc = analysis.document();
            let op = r.below(23);
            match op {
                0 => e::newline(&mut buf, doc, false),
                1 => e::newline(&mut buf, doc, true),
                2 => drop(e::indent(&mut buf, doc, false)),
                3 => drop(e::indent(&mut buf, doc, true)),
                4 => e::toggle_wrap(&mut buf, "**", "**"),
                5 => e::shift_heading(&mut buf, r.below(2) == 0),
                6 => e::clear_formatting(&mut buf, doc),
                7 => e::toggle_line_marker(&mut buf, e::LineMarker::Quote),
                8 => drop(e::move_lines(&mut buf, r.below(2) == 0)),
                9 => drop(e::move_section(&mut buf, doc, r.below(2) == 0)),
                10 => drop(e::type_bracket(&mut buf, ["(", "[", "*", "`", "$"][r.below(5)])),
                11 => drop(e::delete_pair(&mut buf)),
                12 => e::paste(&mut buf, PIECES[r.below(PIECES.len())]),
                13 => drop(e::kill_line(&mut buf, doc)),
                14 => drop(e::format_table(&mut buf, doc)),
                15 => drop(e::insert_column(&mut buf, doc, r.below(2) == 0)),
                16 => drop(e::delete_column(&mut buf, doc)),
                17 => drop(e::insert_row(&mut buf, doc, r.below(2) == 0)),
                18 => drop(e::delete_row(&mut buf, doc)),
                19 => buf.delete_backward(),
                20 => buf.insert(PIECES[r.below(PIECES.len())]),
                21 => e::insert_footnote(&mut buf),
                _ => {
                    let to = r.at(buf.text());
                    let from = e::widen_deletion(doc, a.min(b)..a.max(b));
                    e::move_text(&mut buf, doc, from, to, r.below(2) == 0);
                }
            }
            let (t, sel) = (buf.text(), buf.selection());
            assert!(
                [sel.anchor, sel.head].iter().all(|&p| p <= t.len() && t.is_char_boundary(p)),
                "command {op} on {before:?} left {sel:?} in {t:?}"
            );
            let analysis = rinc::analyze(t);
            let doc = analysis.document();
            let _ = rinee_core::html::render(t, doc, sel.range(), &rinee_core::html::NoResources);
        }
    }
}
