//! The document's owner: one writer, and immutable snapshots of what it
//! published.
//!
//! A [`Session`] holds the text's current [`Snapshot`] (its revision's
//! text, analysis, presentation and diagnostics) and the selection, which
//! together are a [`State`]. Text changes only through [`Session::commit`]:
//! a [`Change`] is built against a `State`, so it records the version it
//! came from, and the selection when it read it; a change whose origin is
//! no longer current is rejected, never adjusted. A commit validates
//! everything first, analyzes the new text once, then swaps in the text,
//! its history entry and its snapshot together.
//!
//! Offsets are byte offsets into the UTF-8 text, on character boundaries.

use std::ops::Range;
use std::sync::Arc;

use rinc::Analysis;

use crate::diagnostics::Diagnostic;

/// A cell's place in a table: its row, the first header row 0, and its
/// column.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Slot {
    pub row: usize,
    pub column: usize,
}

/// A table's cells, by two corners of their rectangle: the one it was
/// started from, which is the active cell, and the one that moves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct CellSpan {
    pub anchor: Slot,
    pub head: Slot,
}

/// A selection: `anchor` stays put while `head` moves with the caret. Or
/// cells of the table a caret is in, which is then at the end of the active
/// one's text, or at the start of a table whose cells are a file's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
    pub cells: Option<CellSpan>,
}

impl Selection {
    pub fn caret(pos: usize) -> Self {
        Self::new(pos, pos)
    }

    pub fn new(anchor: usize, head: usize) -> Self {
        Self { anchor, head, cells: None }
    }

    /// `cells` of the table `at` is in.
    pub fn of_cells(at: usize, cells: CellSpan) -> Self {
        Self { anchor: at, head: at, cells: Some(cells) }
    }

    /// Its ends each moved by `f`, its cells the same.
    fn map(self, f: impl Fn(usize) -> usize) -> Self {
        Self { anchor: f(self.anchor), head: f(self.head), cells: self.cells }
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }
}

/// What kind of user action produced a change; consecutive changes of the
/// same kind at adjacent positions are merged into one undo step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKind {
    Typing,
    Deleting,
    /// Never merged (paste, formatting commands, newlines, ...).
    Other,
}

/// Which session: opening a document starts a new one, with an id from a
/// counter the app owns, so a revision count starting again at 0 is never
/// taken for an older one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionId(pub u64);

/// A published revision of a session's text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Version {
    pub session: SessionId,
    pub revision: u64,
}

/// What Rinee shows of a revision besides its text: the localized numbers
/// and reference texts, the citations and list as the style writes them,
/// and the outline.
#[derive(Clone, Debug, PartialEq)]
pub struct Presentation {
    pub numbering: crate::refs::Numbering,
    pub bibliography: crate::cite::Bibliography,
    pub outline: Vec<crate::outline::Entry>,
}

/// One revision: its text's analysis and all that is derived from it.
/// Immutable, and built only by its session.
#[derive(Debug)]
pub struct Snapshot {
    version: Version,
    analysis: Arc<Analysis>,
    presentation: Presentation,
    diagnostics: Vec<Diagnostic>,
}

impl Snapshot {
    /// Analyzes `text`, once, and derives the rest.
    fn build(version: Version, text: String) -> Snapshot {
        let analysis = rinc::analyze(text);
        let numbering = crate::refs::numbering(&analysis);
        let presentation = Presentation {
            bibliography: crate::cite::bibliography(&analysis),
            outline: crate::outline::outline(analysis.document(), &numbering),
            numbering,
        };
        let diagnostics = crate::diagnostics::check(&analysis);
        Snapshot { version, analysis: Arc::new(analysis), presentation, diagnostics }
    }

    pub fn version(&self) -> Version {
        self.version
    }

    pub fn text(&self) -> &str {
        self.analysis.text()
    }

    pub fn analysis(&self) -> &Arc<Analysis> {
        &self.analysis
    }

    pub fn presentation(&self) -> &Presentation {
        &self.presentation
    }

    /// rinc's diagnostics and Rinee's checks of the text alone, in source
    /// order.
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }
}

/// A snapshot and the selection in it: what editing operations and
/// completion read. Moving the caret makes a new `State`, not a revision.
#[derive(Clone, Debug)]
pub struct State {
    snapshot: Arc<Snapshot>,
    selection: Selection,
}

/// A position held over time (by a panel, the completion popup, an async
/// result): it resolves only in the version it was made in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Anchor {
    version: Version,
    offset: usize,
}

impl Anchor {
    pub fn version(&self) -> Version {
        self.version
    }
}

impl State {
    pub fn snapshot(&self) -> &Arc<Snapshot> {
        &self.snapshot
    }

    pub fn version(&self) -> Version {
        self.snapshot.version
    }

    pub fn text(&self) -> &str {
        self.snapshot.text()
    }

    pub fn analysis(&self) -> &Analysis {
        &self.snapshot.analysis
    }

    pub fn selection(&self) -> Selection {
        self.selection
    }

    /// `offset`, to hold past this state.
    pub fn anchor(&self, offset: usize) -> Anchor {
        Anchor { version: self.version(), offset }
    }

    /// Where `anchor` is in this state's text: `None` if it was made in
    /// another version, or isn't on a character of it.
    pub fn resolve(&self, anchor: Anchor) -> Option<usize> {
        let fits = anchor.version == self.version() && self.text().is_char_boundary(anchor.offset);
        fits.then_some(anchor.offset)
    }
}

/// `range` of the base text replaced by `text`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Replace {
    pub range: Range<usize>,
    pub text: String,
}

/// Why replacements don't fit the text they are for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Invalid {
    /// A range ends before it starts, or past the text.
    OutOfBounds,
    /// A range ends inside a character.
    NotOnCharacter,
    /// Ranges are out of order or overlap.
    Overlapping,
}

/// What a change does with the selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Origin {
    /// It was computed from `selection`, and sets `after`.
    At { selection: Selection, after: Selection },
    /// It ignores the selection: the current one is mapped through it.
    Keeping,
    /// It ignores the selection, and places `after`.
    Placing { after: Selection },
}

/// What a change made from a scratch result does with the selection: as
/// [`Change::at`], [`Change::keeping`] or [`Change::placing`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Intent {
    At { after: Selection },
    Keeping,
    Placing { after: Selection },
}

/// What an editing operation returns: its change, and the kind of edit it
/// is, which decides whether it joins the undo step before it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub change: Change,
    pub kind: EditKind,
}

/// Replacements of one version's text, bound to the state they were made
/// from: its version and, if they read it, its selection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    base: Version,
    origin: Origin,
    /// Sorted, not overlapping, each changing the text.
    edits: Vec<Replace>,
}

impl Change {
    /// Replacements computed from `st`'s selection, leaving `after`.
    pub fn at(st: &State, edits: Vec<Replace>, after: Selection) -> Result<Change, Invalid> {
        Self::new(st, edits, Origin::At { selection: st.selection, after })
    }

    /// Replacements that don't read the selection: the selection when they
    /// are committed is mapped through them.
    pub fn keeping(st: &State, edits: Vec<Replace>) -> Result<Change, Invalid> {
        Self::new(st, edits, Origin::Keeping)
    }

    /// Replacements that don't read the selection, placing `after`.
    pub fn placing(st: &State, edits: Vec<Replace>, after: Selection) -> Result<Change, Invalid> {
        Self::new(st, edits, Origin::Placing { after })
    }

    /// The change from `st`'s text to `new_text`, which an operation worked
    /// out on scratch text of its own: one replacement, of what differs
    /// between their common start and end.
    pub fn between(st: &State, new_text: &str, intent: Intent) -> Change {
        let old = st.text();
        let mut start = old.bytes().zip(new_text.bytes()).take_while(|(a, b)| a == b).count();
        while !old.is_char_boundary(start) {
            start -= 1;
        }
        let most = old.len().min(new_text.len()) - start;
        let mut common = old.bytes().rev().zip(new_text.bytes().rev()).take(most).take_while(|(a, b)| a == b).count();
        while !old.is_char_boundary(old.len() - common) {
            common -= 1;
        }
        let range = start..old.len() - common;
        let text = new_text[start..new_text.len() - common].to_owned();
        let origin = match intent {
            Intent::At { after } => Origin::At { selection: st.selection, after },
            Intent::Keeping => Origin::Keeping,
            Intent::Placing { after } => Origin::Placing { after },
        };
        let edits = if range.is_empty() && text.is_empty() { Vec::new() } else { vec![Replace { range, text }] };
        Change { base: st.version(), origin, edits }
    }

    fn new(st: &State, edits: Vec<Replace>, origin: Origin) -> Result<Change, Invalid> {
        let edits = normalized(st.text(), edits)?;
        Ok(Change { base: st.version(), origin, edits })
    }

    /// Its replacements, sorted, against the text of the version it came
    /// from.
    pub fn edits(&self) -> &[Replace] {
        &self.edits
    }

    pub fn base(&self) -> Version {
        self.base
    }

    /// The selection it leaves, `current` being the one there is.
    pub(crate) fn after(&self, current: Selection) -> Selection {
        match self.origin {
            Origin::At { after, .. } | Origin::Placing { after } => after,
            Origin::Keeping => current.map(|pos| mapped(pos, &self.edits)),
        }
    }
}

/// `edits` checked against `text`: in bounds, on characters, sorted and
/// apart (touching is fine); insertions at one point joined, and those
/// that change nothing dropped.
fn normalized(text: &str, edits: Vec<Replace>) -> Result<Vec<Replace>, Invalid> {
    let mut out: Vec<Replace> = Vec::with_capacity(edits.len());
    for e in edits {
        if e.range.start > e.range.end || e.range.end > text.len() {
            return Err(Invalid::OutOfBounds);
        }
        if !text.is_char_boundary(e.range.start) || !text.is_char_boundary(e.range.end) {
            return Err(Invalid::NotOnCharacter);
        }
        if let Some(last) = out.last_mut() {
            if e.range.start < last.range.end || e.range.start < last.range.start {
                return Err(Invalid::Overlapping);
            }
            if last.range.is_empty() && e.range.is_empty() && last.range.start == e.range.start {
                last.text.push_str(&e.text);
                continue;
            }
        }
        out.push(e);
    }
    out.retain(|e| text[e.range.clone()] != *e.text);
    Ok(out)
}

/// `edits` (normalized against `text`) applied to it.
fn applied(text: &str, edits: &[Replace]) -> String {
    let growth: usize = edits.iter().map(|e| e.text.len()).sum();
    let mut out = String::with_capacity(text.len() + growth);
    let mut at = 0;
    for e in edits {
        out.push_str(&text[at..e.range.start]);
        out.push_str(&e.text);
        at = e.range.end;
    }
    out.push_str(&text[at..]);
    out
}

/// Where `pos` of the text before `edits` is after them: before a
/// replacement it stays; inside one, it goes to its text's end; at or after
/// one's end, it shifts by its change in length.
fn mapped(pos: usize, edits: &[Replace]) -> usize {
    let mut shift: isize = 0;
    for e in edits {
        if pos < e.range.start || (pos == e.range.start && !e.range.is_empty()) {
            break;
        }
        if pos < e.range.end {
            return (e.range.start as isize + shift) as usize + e.text.len();
        }
        shift += e.text.len() as isize - e.range.len() as isize;
    }
    (pos as isize + shift) as usize
}

/// Why a change wasn't committed. Nothing changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rejected {
    /// It was made from a version, or a selection, that is no longer
    /// current.
    Stale,
    /// It doesn't fit the text, or leaves the selection off it.
    Invalid,
}

/// What a commit, undo or redo published: the snapshot before and after.
/// The same snapshot twice when the text didn't change.
#[derive(Clone, Debug)]
pub struct Committed {
    pub old: Arc<Snapshot>,
    pub new: Arc<Snapshot>,
}

/// One commit: its replacements, their inverses, and the selection before
/// and after.
#[derive(Clone, Debug)]
struct Entry {
    forward: Vec<Replace>,
    /// Against the text `forward` makes.
    inverse: Vec<Replace>,
    before: Selection,
    after: Selection,
    kind: EditKind,
}

/// Where a document's resources (its images, a font beside it) are
/// found: beside the file at `path`. It is neither a revision nor an
/// analysis. Saving elsewhere or moving the file gives a new context, with
/// a new `id`, and only what was made from resources is made again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceContext {
    id: u64,
    path: Option<String>,
}

impl ResourceContext {
    /// A new context, with an id no other context has.
    pub fn new(path: Option<String>) -> ResourceContext {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        ResourceContext { id: NEXT.fetch_add(1, Ordering::Relaxed), path }
    }

    /// The context a request names: the one with `id`, as the frontend
    /// made it, for a backend to resolve resources in and tag what it
    /// answers with.
    pub(crate) fn received(id: u64, path: Option<String>) -> ResourceContext {
        ResourceContext { id, path }
    }

    /// What keys everything made from resources.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// The document's file, which resources are found beside; `None`
    /// before it is saved.
    pub fn path(&self) -> Option<&str> {
        self.path.as_deref()
    }
}

/// The owner of a document's text: the only writer.
#[derive(Debug)]
pub struct Session {
    state: State,
    resources: ResourceContext,
    undo: Vec<Entry>,
    redo: Vec<Entry>,
}

impl Session {
    /// A session of `text`, at revision 0, the caret at its start.
    pub fn new(id: SessionId, text: String) -> Session {
        let snapshot = Snapshot::build(Version { session: id, revision: 0 }, text);
        let state = State { snapshot: Arc::new(snapshot), selection: Selection::default() };
        Session { state, resources: ResourceContext::new(None), undo: Vec::new(), redo: Vec::new() }
    }

    pub fn resources(&self) -> &ResourceContext {
        &self.resources
    }

    /// Finds resources in `resources` from now on. No revision.
    pub fn set_resources(&mut self, resources: ResourceContext) {
        self.resources = resources;
    }

    /// The current snapshot and selection.
    pub fn state(&self) -> State {
        self.state.clone()
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Moves the selection, each end to the character boundary at or
    /// before it. No revision.
    pub fn set_selection(&mut self, sel: Selection) {
        let text = self.state.text();
        let clamp = |mut pos: usize| {
            pos = pos.min(text.len());
            while !text.is_char_boundary(pos) {
                pos -= 1;
            }
            pos
        };
        self.state.selection = sel.map(clamp);
    }

    /// Ends the current undo step: the next edit starts a new one.
    pub fn break_undo_group(&mut self) {
        if let Some(last) = self.undo.last_mut() {
            last.kind = EditKind::Other;
        }
    }

    /// Applies `c`, if it was made from the current version (and selection,
    /// if it read it), as one undo step of `kind`.
    pub fn commit(&mut self, c: Change, kind: EditKind) -> Result<Committed, Rejected> {
        let current = &self.state;
        if c.base != current.version() {
            return Err(Rejected::Stale);
        }
        if let Origin::At { selection, .. } = c.origin
            && selection != current.selection
        {
            return Err(Rejected::Stale);
        }
        let old_text = current.text();
        let after = c.after(current.selection);
        let edits = normalized(old_text, c.edits).map_err(|_| Rejected::Invalid)?;
        let unchanged = Committed { old: current.snapshot.clone(), new: current.snapshot.clone() };
        if edits.is_empty() {
            if !on_characters(old_text, after) {
                return Err(Rejected::Invalid);
            }
            self.state.selection = after;
            return Ok(unchanged);
        }
        let new_text = applied(old_text, &edits);
        if !on_characters(&new_text, after) {
            return Err(Rejected::Invalid);
        }
        let entry =
            Entry { inverse: inverse(old_text, &edits), forward: edits, before: current.selection, after, kind };
        self.publish(new_text, after);
        self.redo.clear();
        if !self.undo.last_mut().is_some_and(|last| merge(last, &entry)) {
            self.undo.push(entry);
        }
        Ok(Committed { old: unchanged.old, new: self.state.snapshot.clone() })
    }

    /// Undoes the last commit: a published revision of its own.
    pub fn undo(&mut self) -> Option<Committed> {
        let entry = self.undo.pop()?;
        let old = self.state.snapshot.clone();
        self.publish(applied(old.text(), &entry.inverse), entry.before);
        self.redo.push(entry);
        Some(Committed { old, new: self.state.snapshot.clone() })
    }

    /// Redoes the last undone commit: a published revision of its own.
    pub fn redo(&mut self) -> Option<Committed> {
        let entry = self.redo.pop()?;
        let old = self.state.snapshot.clone();
        self.publish(applied(old.text(), &entry.forward), entry.after);
        self.undo.push(entry);
        Some(Committed { old, new: self.state.snapshot.clone() })
    }

    /// Makes `text` the next revision, with `selection`.
    fn publish(&mut self, text: String, selection: Selection) {
        let mut version = self.state.version();
        version.revision += 1;
        let snapshot = Arc::new(Snapshot::build(version, text));
        self.state = State { snapshot, selection };
    }
}

fn on_characters(text: &str, sel: Selection) -> bool {
    [sel.anchor, sel.head].iter().all(|&p| p <= text.len() && text.is_char_boundary(p))
}

/// The replacements that undo `edits` (normalized against `text`), against
/// the text they make: each shifted by the change in length of those
/// before it.
fn inverse(text: &str, edits: &[Replace]) -> Vec<Replace> {
    let mut shift: isize = 0;
    let mut out = Vec::with_capacity(edits.len());
    for e in edits {
        let start = (e.range.start as isize + shift) as usize;
        out.push(Replace { range: start..start + e.text.len(), text: text[e.range.clone()].to_owned() });
        shift += e.text.len() as isize - e.range.len() as isize;
    }
    out
}

/// Folds `next` into `last` when both are one replacement of typing
/// continuing where `last` ended, or of deleting continuing just before it.
fn merge(last: &mut Entry, next: &Entry) -> bool {
    let (Some(l), Some(n)) = (one(&last.forward), one(&next.forward)) else { return false };
    if last.kind != next.kind {
        return false;
    }
    let merged = match next.kind {
        EditKind::Typing if n.range.is_empty() && n.range.start == l.range.start + l.text.len() => {
            Replace { range: l.range.clone(), text: format!("{}{}", l.text, n.text) }
        }
        EditKind::Deleting if n.text.is_empty() && l.text.is_empty() && n.range.end == l.range.start => {
            Replace { range: n.range.start..l.range.end, text: String::new() }
        }
        _ => return false,
    };
    let removed = match next.kind {
        EditKind::Typing => last.inverse[0].text.clone(),
        _ => format!("{}{}", next.inverse[0].text, last.inverse[0].text),
    };
    last.inverse = vec![Replace { range: merged.range.start..merged.range.start + merged.text.len(), text: removed }];
    last.forward = vec![merged];
    last.after = next.after;
    true
}

fn one(edits: &[Replace]) -> Option<&Replace> {
    match edits {
        [e] => Some(e),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(text: &str) -> Session {
        Session::new(SessionId(7), text.to_owned())
    }

    fn rep(range: Range<usize>, text: &str) -> Replace {
        Replace { range, text: text.to_owned() }
    }

    fn text(s: &Session) -> String {
        s.state().text().to_owned()
    }

    #[test]
    fn a_session_publishes_one_analyzed_snapshot_per_revision() {
        let mut s = session("# A {#a}\n\nSee @ref(a).");
        let st = s.state();
        assert_eq!(st.version(), Version { session: SessionId(7), revision: 0 });
        assert_eq!(st.analysis().text(), st.text());
        assert_eq!(st.snapshot().presentation().numbering.targets.len(), 1);
        let c = Change::at(&st, vec![rep(2..3, "B")], Selection::caret(3));
        let done = s.commit(c.unwrap(), EditKind::Other).unwrap();
        assert_eq!(done.old.version().revision, 0);
        assert_eq!(done.new.version().revision, 1);
        assert_eq!(done.new.analysis().text(), "# B {#a}\n\nSee @ref(a).");
        assert_eq!(s.state().selection(), Selection::caret(3));
        // Moving the caret is no revision.
        s.set_selection(Selection::caret(0));
        assert_eq!(s.state().version().revision, 1);
    }

    #[test]
    fn undo_and_redo_restore_selected_cells() {
        let mut s = session("abc");
        let cells = CellSpan { anchor: Slot { row: 1, column: 0 }, head: Slot { row: 2, column: 1 } };
        let before = Selection::of_cells(1, cells);
        s.set_selection(before);
        assert_eq!((before.range(), before.is_empty()), (1..1, true));
        let after = Selection::of_cells(0, cells);
        s.commit(Change::at(&s.state(), vec![rep(0..1, "")], after).unwrap(), EditKind::Other).unwrap();
        s.undo();
        assert_eq!(s.state().selection(), before);
        s.redo();
        assert_eq!(s.state().selection(), after);
        // A change made elsewhere moves the place, and keeps the cells.
        s.commit(Change::keeping(&s.state(), vec![rep(0..0, "xy")]).unwrap(), EditKind::Other).unwrap();
        assert_eq!(s.state().selection(), Selection::of_cells(2, cells));
    }

    #[test]
    fn resources_are_neither_a_revision_nor_an_analysis() {
        let mut s = session("![a](a.png)");
        let st = s.state();
        assert_eq!(s.resources().path(), None);
        let saved = ResourceContext::new(Some("/docs/a.rin".to_owned()));
        let moved = ResourceContext::new(Some("/docs/a.rin".to_owned()));
        // Each context is new, even for the same place.
        assert_ne!(saved.id(), moved.id());
        assert_ne!(saved.id(), s.resources().id());
        s.set_resources(saved.clone());
        assert_eq!(s.resources(), &saved);
        assert!(Arc::ptr_eq(s.state().snapshot(), st.snapshot()), "the snapshot is untouched");
        assert!(!s.can_undo());
    }

    #[test]
    fn changes_are_validated_against_their_base() {
        let st = session("héllo").state();
        assert_eq!(Change::keeping(&st, vec![rep(0..9, "")]).err(), Some(Invalid::OutOfBounds));
        assert_eq!(Change::keeping(&st, vec![rep(2..3, "")]).err(), Some(Invalid::NotOnCharacter));
        assert_eq!(Change::keeping(&st, vec![rep(Range { start: 3, end: 1 }, "")]).err(), Some(Invalid::OutOfBounds));
        assert_eq!(Change::keeping(&st, vec![rep(3..5, ""), rep(0..1, "")]).err(), Some(Invalid::Overlapping));
        assert_eq!(Change::keeping(&st, vec![rep(0..4, ""), rep(3..5, "")]).err(), Some(Invalid::Overlapping));
        // Touching is allowed; two insertions at one point become one;
        // a replacement that changes nothing is dropped.
        let c = Change::keeping(&st, vec![rep(0..1, "H"), rep(1..1, "a"), rep(1..1, "b"), rep(1..3, "é")]).unwrap();
        assert_eq!(c.edits(), [rep(0..1, "H"), rep(1..1, "ab")]);
    }

    #[test]
    fn a_stale_change_is_rejected_never_adjusted() {
        let mut s = session("abc");
        let old = s.state();
        s.commit(Change::keeping(&old, vec![rep(0..0, "x")]).unwrap(), EditKind::Other).unwrap();
        let again = Change::keeping(&old, vec![rep(0..0, "y")]).unwrap();
        assert_eq!(s.commit(again, EditKind::Other).err(), Some(Rejected::Stale));
        // `at` also needs the selection it read.
        let st = s.state();
        assert_eq!(st.selection(), Selection::caret(1));
        let typed = Change::at(&st, vec![rep(4..4, "!")], Selection::caret(5)).unwrap();
        s.set_selection(Selection::caret(2));
        assert_eq!(s.commit(typed, EditKind::Typing).err(), Some(Rejected::Stale));
        assert_eq!(text(&s), "xabc");
        // A change from another session is stale too.
        let other = session("xabc").state();
        let foreign = Change::keeping(&other, vec![rep(0..1, "")]).unwrap();
        let mut s2 = Session::new(SessionId(8), "xabc".to_owned());
        assert_eq!(s2.commit(foreign, EditKind::Other).err(), Some(Rejected::Stale));
    }

    #[test]
    fn keeping_maps_the_current_selection_and_placing_sets_one() {
        let mut s = session("0123456789");
        s.set_selection(Selection::new(2, 8));
        let st = s.state();
        // Before a replacement: stays; inside: to its text's end; at or
        // after its end: shifts.
        let c = Change::keeping(&st, vec![rep(0..1, "ab"), rep(5..9, "x")]).unwrap();
        s.commit(c, EditKind::Other).unwrap();
        assert_eq!(text(&s), "ab1234x9");
        assert_eq!(s.state().selection(), Selection::new(3, 7));
        s.set_selection(Selection::caret(2));
        let c = Change::keeping(&s.state(), vec![rep(2..2, "--")]).unwrap();
        s.commit(c, EditKind::Other).unwrap();
        assert_eq!(s.state().selection(), Selection::caret(4), "an insertion at the caret leaves it after");
        let c = Change::placing(&s.state(), vec![rep(0..2, "")], Selection::caret(1)).unwrap();
        s.commit(c, EditKind::Other).unwrap();
        assert_eq!((text(&s), s.state().selection()), ("--1234x9".to_owned(), Selection::caret(1)));
    }

    #[test]
    fn a_change_without_edits_is_no_revision() {
        let mut s = session("abc");
        let st = s.state();
        let same = s.commit(Change::keeping(&st, vec![rep(1..2, "b")]).unwrap(), EditKind::Other).unwrap();
        assert!(Arc::ptr_eq(&same.old, &same.new));
        let moved = s.commit(Change::at(&st, vec![], Selection::caret(2)).unwrap(), EditKind::Other).unwrap();
        assert!(Arc::ptr_eq(&moved.old, &moved.new));
        assert_eq!((s.state().version().revision, s.state().selection()), (0, Selection::caret(2)));
        assert!(!s.can_undo());
    }

    #[test]
    fn a_commit_that_fails_changes_nothing() {
        let mut s = session("abc");
        let st = s.state();
        let c = Change::at(&st, vec![rep(0..3, "")], Selection::caret(2)).unwrap();
        assert_eq!(s.commit(c, EditKind::Other).err(), Some(Rejected::Invalid));
        let c = Change::placing(&session("é").state(), vec![], Selection::caret(1));
        assert!(c.is_ok(), "the selection is checked at commit, against the new text");
        let mut e = Session::new(SessionId(7), "é".to_owned());
        assert_eq!(e.commit(c.unwrap(), EditKind::Other).err(), Some(Rejected::Invalid));
        assert_eq!((text(&s), s.state().version().revision, s.can_undo()), ("abc".to_owned(), 0, false));
    }

    #[test]
    fn undo_and_redo_are_exact_and_published() {
        let mut s = session("one two three");
        s.set_selection(Selection::caret(4));
        let st = s.state();
        let c = Change::at(&st, vec![rep(0..3, "1"), rep(4..7, "2"), rep(8..13, "3")], Selection::caret(3)).unwrap();
        s.commit(c, EditKind::Other).unwrap();
        assert_eq!(text(&s), "1 2 3");
        let undone = s.undo().unwrap();
        assert_eq!((text(&s), s.state().selection()), ("one two three".to_owned(), Selection::caret(4)));
        assert_eq!(undone.new.version().revision, 2);
        let redone = s.redo().unwrap();
        assert_eq!((text(&s), s.state().selection()), ("1 2 3".to_owned(), Selection::caret(3)));
        assert_eq!(redone.new.analysis().text(), "1 2 3");
        assert!(s.redo().is_none());
        s.undo();
        let c = Change::keeping(&s.state(), vec![rep(0..0, "x")]).unwrap();
        s.commit(c, EditKind::Other).unwrap();
        assert!(!s.can_redo(), "history is linear");
    }

    fn typed(s: &mut Session, t: &str) {
        let st = s.state();
        let at = st.selection().head;
        let c = Change::at(&st, vec![rep(st.selection().range(), t)], Selection::caret(at + t.len())).unwrap();
        s.commit(c, EditKind::Typing).unwrap();
    }

    fn backspace(s: &mut Session) {
        let st = s.state();
        let at = st.selection().head;
        let from = st.text()[..at].char_indices().next_back().unwrap().0;
        let c = Change::at(&st, vec![rep(from..at, "")], Selection::caret(from)).unwrap();
        s.commit(c, EditKind::Deleting).unwrap();
    }

    #[test]
    fn typing_and_deleting_merge_as_one_step() {
        let mut s = session("");
        for c in ["h", "é", "l", "l", "o"] {
            typed(&mut s, c);
        }
        backspace(&mut s);
        backspace(&mut s);
        assert_eq!(text(&s), "hél");
        s.undo();
        assert_eq!((text(&s), s.state().selection()), ("héllo".to_owned(), Selection::caret(6)));
        s.undo();
        assert_eq!((text(&s), s.state().selection()), (String::new(), Selection::caret(0)));
        assert!(!s.can_undo());
        // Not when apart, after a break, or with several replacements.
        let mut s = session("ab");
        typed(&mut s, "x");
        s.set_selection(Selection::caret(3));
        typed(&mut s, "y");
        s.break_undo_group();
        typed(&mut s, "z");
        let st = s.state();
        let c = Change::at(&st, vec![rep(0..0, "1"), rep(5..5, "2")], Selection::caret(7)).unwrap();
        s.commit(c, EditKind::Typing).unwrap();
        typed(&mut s, "3");
        let mut texts = vec![text(&s)];
        while s.undo().is_some() {
            texts.push(text(&s));
        }
        assert_eq!(texts, ["1xabyz23", "1xabyz2", "xabyz", "xaby", "xab", "ab"]);
    }

    #[test]
    fn between_diffs_a_scratch_result() {
        let mut s = session("a é b");
        let st = s.state();
        let c = Change::between(&st, "a è b", Intent::At { after: Selection::caret(4) });
        assert_eq!(c.edits(), [rep(2..4, "è")]);
        s.commit(c, EditKind::Other).unwrap();
        assert_eq!(text(&s), "a è b");
        assert!(Change::between(&s.state(), "a è b", Intent::Keeping).edits().is_empty());
        let c = Change::between(&s.state(), "aa è b", Intent::Keeping);
        assert_eq!(c.edits(), [rep(1..1, "a")]);
    }

    #[test]
    fn anchors_resolve_only_in_their_version() {
        let mut s = session("abc");
        let st = s.state();
        let a = st.anchor(2);
        assert_eq!(st.resolve(a), Some(2));
        assert_eq!(st.resolve(st.anchor(9)), None);
        s.commit(Change::keeping(&st, vec![rep(0..0, "x")]).unwrap(), EditKind::Other).unwrap();
        assert_eq!(s.state().resolve(a), None);
        s.set_selection(Selection::caret(1));
        let b = s.state().anchor(1);
        s.set_selection(Selection::caret(2));
        assert_eq!(s.state().resolve(b), Some(1), "a selection is no version");
    }
}
