//! Editing a document as someone typing does.

use rinee_core::edit;
use rinee_core::html::{self, NoResources, ViewBlock};
use rinee_core::session::{Committed, Rejected, Selection, Session, SessionId};

use super::render::drawn;
use super::{count, mid};
use crate::harness::{Bench, Outcome};
use crate::workload::Workload;

/// Typing one character in the middle of the document, then drawing the
/// new text: each execution on a session freshly opened on the workload.
pub struct Keystroke;

impl Bench for Keystroke {
    type Prepared = String;
    type State = Session;
    type Output = Result<(Committed, Vec<ViewBlock>), Rejected>;
    const STATEFUL: bool = true;

    fn prepare(_: &Workload, text: &str) -> String {
        text.to_string()
    }

    fn setup(text: &String) -> Session {
        let mut s = Session::new(SessionId(1), text.clone());
        s.set_selection(Selection::caret(mid(text)));
        s
    }

    fn run(_: &String, s: &mut Session) -> Self::Output {
        let e = edit::insert(&s.state(), "x");
        let c = s.commit(e.change, e.kind)?;
        let a = c.new.analysis();
        let blocks = html::render(a.text(), a.document(), 0..0, &NoResources);
        Ok((c, blocks))
    }

    fn describe(out: &Self::Output) -> Outcome {
        match out {
            Ok((c, blocks)) => {
                let mut meta = vec![("text_bytes", count(c.new.text().len()))];
                meta.extend(drawn(blocks));
                Outcome { ok: true, meta }
            }
            Err(_) => Outcome { ok: false, meta: vec![] },
        }
    }
}
