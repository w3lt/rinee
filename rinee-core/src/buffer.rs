//! The text buffer: the raw document text, the selection, and undo history.
//!
//! All offsets are byte offsets into the UTF-8 text and always lie on char
//! boundaries.

use std::ops::Range;

/// A selection: `anchor` stays put while `head` moves with the caret.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
}

impl Selection {
    pub fn caret(pos: usize) -> Self {
        Self { anchor: pos, head: pos }
    }

    pub fn new(anchor: usize, head: usize) -> Self {
        Self { anchor, head }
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

#[derive(Clone, Debug)]
struct Change {
    start: usize,
    removed: String,
    inserted: String,
    sel_before: Selection,
    sel_after: Selection,
    kind: EditKind,
}

#[derive(Clone, Debug, Default)]
pub struct Buffer {
    text: String,
    sel: Selection,
    undo: Vec<Change>,
    redo: Vec<Change>,
    /// Bumped on every text change; lets views cache derived state.
    revision: u64,
}

impl Buffer {
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into(), ..Self::default() }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn selection(&self) -> Selection {
        self.sel
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Moves the selection, clamping both ends to valid char boundaries.
    pub fn set_selection(&mut self, sel: Selection) {
        self.sel = Selection::new(self.clamp(sel.anchor), self.clamp(sel.head));
    }

    /// Replaces `range` with `text` and puts the caret after the insertion.
    pub fn replace(&mut self, range: Range<usize>, text: &str, kind: EditKind) {
        let start = self.clamp(range.start);
        let end = self.clamp(range.end.max(start));
        let caret = start + text.len();
        self.apply(start..end, text, Selection::caret(caret), kind);
    }

    /// Replaces `range` with `text` and sets an explicit selection afterwards.
    pub fn replace_with_selection(
        &mut self,
        range: Range<usize>,
        text: &str,
        sel_after: Selection,
        kind: EditKind,
    ) {
        let start = self.clamp(range.start);
        let end = self.clamp(range.end.max(start));
        self.apply(start..end, text, sel_after, kind);
    }

    /// Inserts text at the selection, replacing any selected text.
    pub fn insert(&mut self, text: &str) {
        let kind = if text.contains('\n') { EditKind::Other } else { EditKind::Typing };
        self.replace(self.sel.range(), text, kind);
    }

    /// Deletes the selection, or the char before the caret.
    pub fn delete_backward(&mut self) {
        let range = if self.sel.is_empty() {
            self.prev_boundary(self.sel.head)..self.sel.head
        } else {
            self.sel.range()
        };
        if !range.is_empty() {
            self.replace(range, "", EditKind::Deleting);
        }
    }

    /// Deletes the selection, or the char after the caret.
    pub fn delete_forward(&mut self) {
        let range = if self.sel.is_empty() {
            self.sel.head..self.next_boundary(self.sel.head)
        } else {
            self.sel.range()
        };
        if !range.is_empty() {
            let start = range.start;
            self.replace_with_selection(range, "", Selection::caret(start), EditKind::Other);
        }
    }

    pub fn undo(&mut self) -> bool {
        let Some(change) = self.undo.pop() else { return false };
        let end = change.start + change.inserted.len();
        self.text.replace_range(change.start..end, &change.removed);
        self.sel = change.sel_before;
        self.revision += 1;
        self.redo.push(change);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(change) = self.redo.pop() else { return false };
        let end = change.start + change.removed.len();
        self.text.replace_range(change.start..end, &change.inserted);
        self.sel = change.sel_after;
        self.revision += 1;
        self.undo.push(change);
        true
    }

    /// Ends the current undo group so the next edit starts a new step.
    pub fn break_undo_group(&mut self) {
        if let Some(last) = self.undo.last_mut() {
            last.kind = EditKind::Other;
        }
    }

    /// The char boundary before `pos` (or 0).
    pub fn prev_boundary(&self, pos: usize) -> usize {
        self.text[..pos].char_indices().next_back().map_or(0, |(i, _)| i)
    }

    /// The char boundary after `pos` (or the text length).
    pub fn next_boundary(&self, pos: usize) -> usize {
        self.text[pos..].chars().next().map_or(pos, |c| pos + c.len_utf8())
    }

    fn clamp(&self, pos: usize) -> usize {
        let mut pos = pos.min(self.text.len());
        while !self.text.is_char_boundary(pos) {
            pos -= 1;
        }
        pos
    }

    fn apply(&mut self, range: Range<usize>, text: &str, sel_after: Selection, kind: EditKind) {
        if range.is_empty() && text.is_empty() {
            self.sel = sel_after;
            return;
        }
        let removed = self.text[range.clone()].to_owned();
        self.text.replace_range(range.clone(), text);
        self.revision += 1;
        self.redo.clear();

        if let Some(last) = self.undo.last_mut()
            && merge(last, range.start, &removed, text, kind)
        {
            last.sel_after = sel_after;
        } else {
            self.undo.push(Change {
                start: range.start,
                removed,
                inserted: text.to_owned(),
                sel_before: self.sel,
                sel_after,
                kind,
            });
        }
        self.sel = sel_after;
    }
}

/// Tries to fold a new change into the previous undo step.
fn merge(last: &mut Change, start: usize, removed: &str, inserted: &str, kind: EditKind) -> bool {
    if kind != last.kind {
        return false;
    }
    match kind {
        // Typing continues right where the previous insertion ended.
        EditKind::Typing => {
            if removed.is_empty() && start == last.start + last.inserted.len() {
                last.inserted.push_str(inserted);
                return true;
            }
            false
        }
        // Backspacing continues right before the previous deletion.
        EditKind::Deleting => {
            if inserted.is_empty() && last.inserted.is_empty() && start + removed.len() == last.start {
                last.removed.insert_str(0, removed);
                last.start = start;
                return true;
            }
            false
        }
        EditKind::Other => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(s: &str) -> Buffer {
        let mut b = Buffer::new("");
        for c in s.chars() {
            b.insert(&c.to_string());
        }
        b
    }

    #[test]
    fn typing_inserts_at_caret() {
        let b = typed("héllo");
        assert_eq!(b.text(), "héllo");
        assert_eq!(b.selection(), Selection::caret(6));
    }

    #[test]
    fn insert_replaces_selection() {
        let mut b = Buffer::new("hello world");
        b.set_selection(Selection::new(11, 6));
        b.insert("rinee");
        assert_eq!(b.text(), "hello rinee");
        assert_eq!(b.selection(), Selection::caret(11));
    }

    #[test]
    fn backspace_removes_whole_chars() {
        let mut b = Buffer::new("aé");
        b.set_selection(Selection::caret(3));
        b.delete_backward();
        assert_eq!(b.text(), "a");
        assert_eq!(b.selection(), Selection::caret(1));
        b.delete_backward();
        b.delete_backward();
        assert_eq!(b.text(), "");
    }

    #[test]
    fn delete_forward_keeps_caret() {
        let mut b = Buffer::new("abc");
        b.set_selection(Selection::caret(1));
        b.delete_forward();
        assert_eq!(b.text(), "ac");
        assert_eq!(b.selection(), Selection::caret(1));
    }

    #[test]
    fn selection_is_clamped_to_char_boundaries() {
        let mut b = Buffer::new("é");
        b.set_selection(Selection::caret(1));
        assert_eq!(b.selection(), Selection::caret(0));
        b.set_selection(Selection::caret(99));
        assert_eq!(b.selection(), Selection::caret(2));
    }

    #[test]
    fn consecutive_typing_is_one_undo_step() {
        let mut b = typed("abc");
        assert!(b.undo());
        assert_eq!(b.text(), "");
        assert!(!b.can_undo());
        assert!(b.redo());
        assert_eq!(b.text(), "abc");
        assert_eq!(b.selection(), Selection::caret(3));
    }

    #[test]
    fn consecutive_backspace_is_one_undo_step() {
        let mut b = Buffer::new("abcd");
        b.set_selection(Selection::caret(4));
        b.delete_backward();
        b.delete_backward();
        assert_eq!(b.text(), "ab");
        b.undo();
        assert_eq!(b.text(), "abcd");
        assert_eq!(b.selection(), Selection::caret(4));
    }

    #[test]
    fn caret_jump_starts_new_undo_step() {
        let mut b = typed("ab");
        b.set_selection(Selection::caret(0));
        b.insert("x");
        assert_eq!(b.text(), "xab");
        b.undo();
        assert_eq!(b.text(), "ab");
        b.undo();
        assert_eq!(b.text(), "");
    }

    #[test]
    fn break_undo_group_splits_typing() {
        let mut b = typed("ab");
        b.break_undo_group();
        b.insert("c");
        b.undo();
        assert_eq!(b.text(), "ab");
    }

    #[test]
    fn new_edit_clears_redo() {
        let mut b = typed("ab");
        b.undo();
        b.insert("z");
        assert!(!b.can_redo());
    }

    #[test]
    fn revision_tracks_changes() {
        let mut b = Buffer::new("");
        let r0 = b.revision();
        b.insert("a");
        assert!(b.revision() > r0);
        let r1 = b.revision();
        b.set_selection(Selection::caret(0));
        assert_eq!(b.revision(), r1);
    }
}
