//! Random Markdown-like text through the parser, every export and the
//! editing commands: every analysis is valid, none may panic (in the editor a panic ends the
//! window), make an edit the session rejects, or leave the selection
//! inside a character. A fixed seed keeps
//! runs repeatable; each failure found this way has its own test too.

use rinee_core::edit as e;
use rinee_core::session::{Edit, Selection, Session, SessionId};

mod common;

use common::{PIECES, Rng};

#[test]
fn random_text_parses_draws_and_exports() {
    let mut r = Rng(0x9E37_79B9_7F4A_7C15);
    for _ in 0..3000 {
        let s = r.text();
        let analysis = rinc::analyze(s.as_str());
        assert_eq!(analysis.validate(), Ok(()), "{s:?}");
        let doc = analysis.document();
        let (a, b) = (r.at(&s), r.at(&s));
        let _ = rinee_core::html::render(&s, doc, a.min(b)..a.max(b), &rinee_core::html::NoResources);
    }
}

#[test]
fn random_edits_keep_the_selection_on_characters() {
    let mut r = Rng(0x2545_F491_4F6C_DD1D);
    for _ in 0..3000 {
        let mut s = Session::new(SessionId(1), r.text());
        for _ in 0..8 {
            let st = s.state();
            let (a, b) = (r.at(st.text()), r.at(st.text()));
            s.set_selection(Selection::new(a, if r.below(2) == 0 { a } else { b }));
            let st = s.state();
            let before = (st.text().to_owned(), st.selection());
            let op = r.below(24);
            let edit: Option<Edit> = match op {
                0 => Some(e::newline(&st, false)),
                1 => Some(e::newline(&st, true)),
                2 => e::indent(&st, false),
                3 => e::indent(&st, true),
                4 => Some(e::toggle_wrap(&st, "**", "**")),
                5 => e::shift_heading(&st, r.below(2) == 0),
                6 => Some(e::clear_formatting(&st)),
                7 => Some(e::toggle_line_marker(&st, e::LineMarker::Quote)),
                8 => e::move_lines(&st, r.below(2) == 0),
                9 => e::move_section(&st, r.below(2) == 0),
                10 => e::type_bracket(&st, ["(", "[", "*", "`", "$"][r.below(5)]),
                11 => e::delete_pair(&st),
                12 => Some(e::paste(&st, PIECES[r.below(PIECES.len())])),
                13 => Some(e::kill_line(&st).0),
                14 => e::format_table(&st),
                15 => e::insert_column(&st, r.below(2) == 0),
                16 => e::delete_column(&st),
                17 => e::insert_row(&st, r.below(2) == 0),
                18 => e::delete_row(&st),
                19 => e::delete_backward(&st),
                20 => Some(e::insert(&st, PIECES[r.below(PIECES.len())])),
                21 => Some(e::insert_footnote(&st)),
                22 => e::close_block(&st),
                _ => {
                    let to = r.at(st.text());
                    let from = e::widen_deletion(st.analysis().document(), a.min(b)..a.max(b));
                    Some(e::move_text(&st, from, to, r.below(2) == 0))
                }
            };
            if let Some(edit) = edit
                && let Err(why) = s.commit(edit.change, edit.kind)
            {
                panic!("command {op} on {before:?}: {why:?}");
            }
            let st = s.state();
            let (t, sel) = (st.text(), st.selection());
            assert!(
                [sel.anchor, sel.head].iter().all(|&p| p <= t.len() && t.is_char_boundary(p)),
                "command {op} on {before:?} left {sel:?} in {t:?}"
            );
            let _ = rinee_core::html::render(t, st.analysis().document(), sel.range(), &rinee_core::html::NoResources);
        }
    }
}
