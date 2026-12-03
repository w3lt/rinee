//! Random changes through a session: undo steps back through exactly the
//! texts and selections commits started from, however steps merged, to
//! the first; redo comes back to exactly the last.

use rinee_core::session::{Change, EditKind, Replace, Selection, Session, SessionId};

mod common;

use common::{PIECES, Rng};

/// Random replacements of `text`: sorted, apart, on characters.
fn edits(r: &mut Rng, text: &str) -> Vec<Replace> {
    let mut points: Vec<usize> = (0..r.below(4) * 2).map(|_| r.at(text)).collect();
    points.sort();
    let piece = |r: &mut Rng| PIECES[r.below(PIECES.len())].to_owned();
    points.chunks(2).map(|p| Replace { range: p[0]..p[1], text: piece(r) }).collect()
}

type Seen = (String, Selection);

fn seen(s: &Session) -> Seen {
    (s.state().text().to_owned(), s.state().selection())
}

#[test]
fn undo_and_redo_retrace_the_commits_exactly() {
    let mut r = Rng(0x5EED_F00D_5E55_1011);
    for _ in 0..400 {
        let mut s = Session::new(SessionId(1), r.text());
        let mut starts: Vec<Seen> = Vec::new();
        // After the last commit that made a revision: a commit that changes
        // no text only moves the caret, which is no history.
        let mut last = seen(&s);
        for _ in 0..12 {
            let text = s.state().text().to_owned();
            let (a, b) = (r.at(&text), r.at(&text));
            // Typing goes on where it was, now and then.
            if r.below(3) > 0 {
                s.set_selection(Selection::new(a, if r.below(2) == 0 { a } else { b }));
            }
            let st = s.state();
            let at = st.selection().head;
            let (change, kind) = match r.below(3) {
                0 => {
                    let piece = PIECES[r.below(PIECES.len())];
                    let edit = Replace { range: st.selection().range(), text: piece.to_owned() };
                    let after = Selection::caret(st.selection().range().start + piece.len());
                    (Change::at(&st, vec![edit], after), EditKind::Typing)
                }
                1 => {
                    let from = st.text()[..at].char_indices().next_back().map_or(0, |(i, _)| i);
                    let edit = Replace { range: from..at, text: String::new() };
                    (Change::at(&st, vec![edit], Selection::caret(from)), EditKind::Deleting)
                }
                _ => (Change::keeping(&st, edits(&mut r, st.text())), EditKind::Other),
            };
            let before = seen(&s);
            let done = s.commit(change.unwrap(), kind).unwrap_or_else(|e| panic!("{e:?} on {before:?}"));
            if done.old.version() != done.new.version() {
                starts.push(before);
                last = seen(&s);
            }
            assert_eq!(s.state().analysis().text(), s.state().text());
        }
        let mut rest = starts.as_slice();
        while s.undo().is_some() {
            let now = seen(&s);
            let i = rest.iter().rposition(|x| *x == now).unwrap_or_else(|| panic!("undo left {now:?}"));
            rest = &rest[..i];
        }
        if let Some(first) = starts.first() {
            assert_eq!(seen(&s), *first);
        }
        while s.redo().is_some() {}
        assert_eq!(seen(&s), last);
    }
}
