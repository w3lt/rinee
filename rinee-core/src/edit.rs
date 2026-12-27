//! Editing commands: what typing, Enter, Tab and formatting shortcuts do
//! to the source, depending on where the caret is.
//!
//! Each is a pure function of a [`State`]: it returns the [`Edit`] to
//! commit, or `None` when it has nothing to do there. One that takes
//! several steps works them out on a [`Scratch`] of its own, which is
//! never published.

use std::ops::Range;

use crate::session::{Change, Edit, EditKind, Intent, Replace, Selection, State};
use rinc::Color;
use rinc::ast::{Align, Block, BlockKind, Cell, Document, Inline, InlineKind, each_block};

/// The text and selection an operation works on, before it returns its
/// edit: its own, never published.
pub(crate) struct Scratch {
    text: String,
    sel: Selection,
    /// Each replacement made, against the text as it was then, and its kind.
    made: Vec<(Replace, EditKind)>,
}

impl Scratch {
    /// `st`'s text and selection.
    pub(crate) fn new(st: &State) -> Scratch {
        Scratch { text: st.text().to_owned(), sel: st.selection(), made: Vec::new() }
    }

    /// `text`, the caret at its start.
    pub(crate) fn of(text: String) -> Scratch {
        Scratch { text, sel: Selection::default(), made: Vec::new() }
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn selection(&self) -> Selection {
        self.sel
    }

    /// Moves the selection, each end to the character boundary at or
    /// before it.
    pub(crate) fn set_selection(&mut self, sel: Selection) {
        self.sel = Selection::new(self.clamp(sel.anchor), self.clamp(sel.head));
    }

    /// Replaces `range` with `text`, the caret after it.
    pub(crate) fn replace(&mut self, range: Range<usize>, text: &str, kind: EditKind) {
        let start = self.clamp(range.start);
        let caret = start + text.len();
        self.replace_with_selection(range, text, Selection::caret(caret), kind);
    }

    /// Replaces `range` with `text`, leaving `sel_after` selected.
    pub(crate) fn replace_with_selection(
        &mut self,
        range: Range<usize>,
        text: &str,
        sel_after: Selection,
        kind: EditKind,
    ) {
        let start = self.clamp(range.start);
        let end = self.clamp(range.end.max(start));
        if start < end || !text.is_empty() {
            self.text.replace_range(start..end, text);
            self.made.push((Replace { range: start..end, text: text.to_owned() }, kind));
        }
        self.sel = sel_after;
    }

    /// Types `text` over the selection.
    pub(crate) fn insert(&mut self, text: &str) {
        let kind = if text.contains('\n') { EditKind::Other } else { EditKind::Typing };
        self.replace(self.sel.range(), text, kind);
    }

    fn clamp(&self, pos: usize) -> usize {
        let mut pos = pos.min(self.text.len());
        while !self.text.is_char_boundary(pos) {
            pos -= 1;
        }
        pos
    }

    /// The edit from `st`, which this started as, to what it is now, for
    /// an operation that read the selection.
    pub(crate) fn edit(self, st: &State) -> Edit {
        let after = self.sel;
        self.finish(st, Intent::At { after })
    }

    /// As [`edit`](Self::edit), for an operation that places the selection
    /// without reading it.
    pub(crate) fn placed(self, st: &State) -> Edit {
        let after = self.sel;
        self.finish(st, Intent::Placing { after })
    }

    /// One replacement is kept as made, so typing joins the step before
    /// it as it did; several become the one change between the texts.
    fn finish(mut self, st: &State, intent: Intent) -> Edit {
        if let [(edit, kind)] = &mut self.made[..] {
            let (edit, kind) = (std::mem::replace(edit, Replace { range: 0..0, text: String::new() }), *kind);
            let change = match intent {
                Intent::At { after } => Change::at(st, vec![edit], after),
                Intent::Placing { after } => Change::placing(st, vec![edit], after),
                Intent::Keeping => Change::keeping(st, vec![edit]),
            };
            if let Ok(change) = change {
                return Edit { change, kind };
            }
        }
        Edit { change: Change::between(st, &self.text, intent), kind: EditKind::Other }
    }
}

/// Types `text` over the selection.
pub fn insert(st: &State, text: &str) -> Edit {
    let mut buf = Scratch::new(st);
    buf.insert(text);
    buf.edit(st)
}

/// Replaces `range` with `text`, the caret after it.
pub fn replace(st: &State, range: Range<usize>, text: &str) -> Edit {
    let mut buf = Scratch::new(st);
    buf.replace(range, text, EditKind::Other);
    buf.edit(st)
}

/// Deletes the selection, or the character before the caret.
pub fn delete_backward(st: &State) -> Option<Edit> {
    let (sel, src) = (st.selection(), st.text());
    let range = if sel.is_empty() { prev_boundary(src, sel.head)..sel.head } else { sel.range() };
    if range.is_empty() {
        return None;
    }
    let mut buf = Scratch::new(st);
    buf.replace(range, "", EditKind::Deleting);
    Some(buf.edit(st))
}

/// Deletes the selection, or the character after the caret.
pub fn delete_forward(st: &State) -> Option<Edit> {
    let (sel, src) = (st.selection(), st.text());
    let range = if sel.is_empty() { sel.head..next_boundary(src, sel.head) } else { sel.range() };
    if range.is_empty() {
        return None;
    }
    let mut buf = Scratch::new(st);
    let start = range.start;
    buf.replace_with_selection(range, "", Selection::caret(start), EditKind::Other);
    Some(buf.edit(st))
}

/// The character boundary before `pos` (or 0).
pub fn prev_boundary(src: &str, pos: usize) -> usize {
    src[..pos].char_indices().next_back().map_or(0, |(i, _)| i)
}

/// The character boundary after `pos` (or the text's length).
pub fn next_boundary(src: &str, pos: usize) -> usize {
    src[pos..].chars().next().map_or(pos, |c| pos + c.len_utf8())
}

/// Enter (`soft == false`) or Shift+Enter (`soft == true`).
pub fn newline(st: &State, soft: bool) -> Edit {
    let mut buf = Scratch::new(st);
    let doc = st.analysis().document();
    let sel = match buf.selection() {
        s if s.is_empty() && !soft => Selection::caret(past_code_opener(st.analysis(), s.head)),
        s => s,
    };
    let caret = sel.range().start;
    let src = buf.text();
    let ls = line_start(src, caret);
    let line = &src[ls..line_end(src, caret)];
    let ctx = context(&doc.blocks, caret);
    let in_front_matter = doc.front_matter.as_ref().is_some_and(|f| f.span.start < caret && caret < f.span.end);

    let indent: String = line.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
    if !in_front_matter && ctx == Some(Ctx::Table) {
        return table_newline(buf, st, ls, &indent, soft);
    }
    let insert = if in_front_matter || matches!(ctx, Some(Ctx::Code | Ctx::Math)) {
        format!("\n{indent}")
    } else if let Some(item) = list_line(line) {
        if !soft && line[item.content..].trim().is_empty() && caret >= ls + item.content {
            // Enter on an empty item ends the list.
            buf.replace_with_selection(ls..ls + line.len(), "", Selection::caret(ls), EditKind::Other);
            return buf.edit(st);
        }
        if soft {
            // An item is one line: it holds no line break.
            return buf.edit(st);
        }
        format!("\n{}", item.next_marker())
    } else if let Some((prefix, marker_len)) = quote_prefix(line) {
        if !soft && line[marker_len..].trim().is_empty() {
            buf.replace_with_selection(ls..ls + line.len(), "", Selection::caret(ls), EditKind::Other);
            return buf.edit(st);
        }
        if soft { format!("\\\n{prefix}") } else { format!("\n{prefix}") }
    } else if !soft
        && ctx == Some(Ctx::Definition)
        && let Some(prefix) = definition_prefix(line)
    {
        if line[prefix.len()..].trim().is_empty() {
            // Enter on an empty definition ends it, for the next term.
            buf.replace_with_selection(ls..ls + line.len(), "", Selection::caret(ls), EditKind::Other);
            return buf.edit(st);
        }
        // Another definition of the same term.
        format!("\n{prefix}")
    } else if soft {
        format!("\\\n{indent}")
    } else if line.trim().is_empty() || matches!(ctx, Some(Ctx::Continuation)) {
        "\n".to_owned()
    } else {
        "\n\n".to_owned()
    };
    buf.replace(sel.range(), &insert, EditKind::Other);
    buf.edit(st)
}

/// Enter or Shift+Enter in a table, on the line at `ls`, indented by
/// `indent`.
fn table_newline(mut buf: Scratch, st: &State, ls: usize, indent: &str, soft: bool) -> Edit {
    let sel = buf.selection();
    let caret = sel.range().start;
    let src = buf.text();
    let line = &src[ls..line_end(src, caret)];
    // The table the caret is in: where it starts, and how many columns.
    let mut table = None;
    each_block(&st.analysis().document().blocks, &mut |b| {
        if let BlockKind::Table(t) = &b.kind
            && b.span.start <= caret
            && caret <= b.span.end
        {
            table = Some((b.span.start, t.aligns.len()));
        }
    });
    let Some((start, cols)) = table.filter(|_| line.trim().starts_with('|')) else {
        buf.replace(sel.range(), &format!("\n{indent}"), EditKind::Other);
        return buf.edit(st);
    };
    // A cell can't hold a line break, so Shift+Enter in a row does
    // nothing.
    if soft {
        return buf.edit(st);
    }
    // Enter anywhere in a row adds a row below it rather than splitting
    // it; on the header, below the delimiter row.
    let row = format!("\n{indent}|{}", "  |".repeat(cols));
    let end =
        if line_start(src, start) == ls { line_end(src, line_end(src, caret) + 1) } else { ls + line.trim_end().len() };
    let caret_at = end + indent.len() + 3;
    buf.replace_with_selection(end..end, &row, Selection::caret(caret_at), EditKind::Other);
    buf.edit(st)
}

/// Tab (`outdent == false`) or Shift+Tab: in a table, to the next or
/// previous cell; in a code block, indents or outdents the selected lines.
/// `None` where Tab has no meaning (blocks don't nest), so the caller can
/// leave the key alone.
pub fn indent(st: &State, outdent: bool) -> Option<Edit> {
    let mut buf = Scratch::new(st);
    let doc = st.analysis().document();
    if table_tab(&mut buf, doc, outdent) {
        return Some(buf.edit(st));
    }
    let sel = buf.selection();
    let range = sel.range();
    if context(&doc.blocks, range.start) != Some(Ctx::Code) {
        return None;
    }
    let src = buf.text().to_owned();
    let first = line_start(&src, range.start);
    let last_end = line_end(&src, range.end);
    let lines: Vec<(usize, &str)> = {
        let mut v = Vec::new();
        let mut pos = first;
        for l in src[first..last_end].split('\n') {
            v.push((pos, l));
            pos += l.len() + 1;
        }
        v
    };

    let width = 4;
    if !outdent && sel.is_empty() {
        buf.insert(&" ".repeat(width));
        return Some(buf.edit(st));
    }
    let mut out = String::new();
    // Each line's start before and after, and the spaces it gained or lost.
    let mut moves: Vec<(usize, usize, isize)> = Vec::new();
    for (i, (pos, l)) in lines.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let new_pos = first + out.len();
        let d: isize = if outdent {
            let lead = l.bytes().take_while(|&c| c == b' ').count().min(width);
            out.push_str(&l[lead..]);
            -(lead as isize)
        } else if l.is_empty() {
            0
        } else {
            out.push_str(&" ".repeat(width));
            out.push_str(l);
            width as isize
        };
        moves.push((*pos, new_pos, d));
    }
    if out == src[first..last_end] {
        return Some(buf.edit(st));
    }
    // An end keeps its column in its own line, less the spaces taken off
    // it, never before the line's start (nor in the line above).
    let shift = |p: usize| {
        let &(pos, new_pos, d) = moves.iter().rfind(|m| m.0 <= p).unwrap_or(&moves[0]);
        new_pos + ((p - pos) as isize + d).max(0) as usize
    };
    let new_sel = Selection::new(shift(sel.anchor), shift(sel.head));
    buf.replace_with_selection(first..last_end, &out, new_sel, EditKind::Other);
    Some(buf.edit(st))
}

/// Wraps the selection in `open`/`close`, or unwraps it if already wrapped.
pub fn toggle_wrap(st: &State, open: &str, close: &str) -> Edit {
    let mut buf = Scratch::new(st);
    let sel = buf.selection();
    let r = sel.range();
    let src = buf.text();
    let before = r.start.checked_sub(open.len()).filter(|&s| src.is_char_boundary(s) && &src[s..r.start] == open);
    let after = src.get(r.end..r.end + close.len()).filter(|t| *t == close);
    if let (Some(s), Some(_)) = (before, after) {
        let inner = src[r.clone()].to_owned();
        let new_sel = Selection::new(s, s + inner.len());
        buf.replace_with_selection(s..r.end + close.len(), &inner, new_sel, EditKind::Other);
        return buf.edit(st);
    }
    let text = &src[r.clone()];
    if text.len() >= open.len() + close.len() && text.starts_with(open) && text.ends_with(close) && !text.is_empty() {
        let inner = text[open.len()..text.len() - close.len()].to_owned();
        let new_sel = Selection::new(r.start, r.start + inner.len());
        buf.replace_with_selection(r, &inner, new_sel, EditKind::Other);
        return buf.edit(st);
    }
    let wrapped = format!("{open}{text}{close}");
    let new_sel = Selection::new(r.start + open.len(), r.end + open.len());
    buf.replace_with_selection(r, &wrapped, new_sel, EditKind::Other);
    buf.edit(st)
}

/// Colors the selection (text color, or background when `background`).
pub fn color(st: &State, color: Color, background: bool) -> Edit {
    let tag = if background {
        format!("{{bg:{}}}", crate::color::to_hex(color))
    } else {
        format!("{{{}}}", crate::color::to_hex(color))
    };
    toggle_wrap(st, &tag, "{/}")
}

/// Wraps the selection in a link, putting the caret where the URL goes.
pub fn link(st: &State) -> Edit {
    let mut buf = Scratch::new(st);
    let r = buf.selection().range();
    let text = buf.text()[r.clone()].to_owned();
    let replacement = format!("[{text}]()");
    let caret = r.start + text.len() + 3;
    buf.replace_with_selection(r, &replacement, Selection::caret(caret), EditKind::Other);
    buf.edit(st)
}

/// Makes the caret's line a heading of `level` (0 for a paragraph).
pub fn set_heading(st: &State, level: u8) -> Edit {
    let mut buf = Scratch::new(st);
    let sel = buf.selection();
    let src = buf.text();
    let ls = line_start(src, sel.head);
    let line = &src[ls..line_end(src, sel.head)];
    let hashes = line.bytes().take_while(|&c| c == b'#').count();
    let old_prefix = if (1..=6).contains(&hashes) && line[hashes..].starts_with(' ') {
        hashes + 1
    } else if (1..=6).contains(&hashes) && line.len() == hashes {
        hashes
    } else {
        0
    };
    let new_prefix = if level == 0 { String::new() } else { format!("{} ", "#".repeat(level.min(6) as usize)) };
    let delta = new_prefix.len() as isize - old_prefix as isize;
    let shift = |p: usize| if p < ls + old_prefix { ls + new_prefix.len() } else { (p as isize + delta) as usize };
    let new_sel = Selection::new(shift(sel.anchor), shift(sel.head));
    buf.replace_with_selection(ls..ls + old_prefix, &new_prefix, new_sel, EditKind::Other);
    buf.edit(st)
}

/// Raises (`up`) or lowers the caret line one step on the ladder
/// paragraph, Heading 6, …, Heading 1: Paragraph › Increase and Decrease
/// Heading Level. Heading 1 can't go higher, nor a paragraph lower.
pub fn shift_heading(st: &State, up: bool) -> Option<Edit> {
    let src = st.text();
    let caret = st.selection().head;
    let line = &src[line_start(src, caret)..line_end(src, caret)];
    let hashes = line.bytes().take_while(|&c| c == b'#').count();
    let level = if (1..=6).contains(&hashes) && (line.len() == hashes || line[hashes..].starts_with(' ')) {
        hashes as u8
    } else {
        0
    };
    let to = match (level, up) {
        (1, true) | (0, false) => return None,
        (0, true) => 6,
        (6, false) => 0,
        (n, true) => n - 1,
        (n, false) => n + 1,
    };
    Some(set_heading(st, to))
}

/// Takes the markers off every styled text and code span the selection
/// touches (or the caret is inside), keeping links, formulas and the like.
/// Code whose text would turn into markup without its backticks stays: in
/// a callout's title, a `(` or `)` without its pair too, which would leave
/// it open or end it.
pub fn clear_formatting(st: &State) -> Edit {
    let mut buf = Scratch::new(st);
    let doc = st.analysis().document();
    fn visit(src: &str, inlines: &[Inline], r: &Range<usize>, in_title: bool, cuts: &mut Vec<Range<usize>>) {
        for i in inlines {
            let touched = if r.is_empty() {
                i.span.start < r.start && r.start < i.span.end
            } else {
                i.span.start < r.end && r.start < i.span.end
            };
            if !touched {
                continue;
            }
            match &i.kind {
                InlineKind::Code { code, content } => {
                    let markup = code.contains(['*', '_', '~', '^', '=', '[', ']', '{', '\\', '$', '<', '@', '#', '`']);
                    let address = code.starts_with('(') && src[..i.span.start].ends_with(']');
                    if !markup && !address && !(in_title && !parentheses_pair_up(code)) {
                        cuts.push(i.span.start..content.start);
                        cuts.push(content.end..i.span.end);
                    }
                }
                InlineKind::Emph(c)
                | InlineKind::Strong(c)
                | InlineKind::Strike(c)
                | InlineKind::Highlight(c)
                | InlineKind::Sub(c)
                | InlineKind::Sup(c)
                | InlineKind::Color { children: c, .. } => {
                    match (c.first(), c.last()) {
                        (Some(first), Some(last)) => {
                            cuts.push(i.span.start..first.span.start);
                            cuts.push(last.span.end..i.span.end);
                        }
                        _ => cuts.push(i.span.clone()),
                    }
                    visit(src, c, r, in_title, cuts);
                }
                InlineKind::Link { children, .. } => visit(src, children, r, in_title, cuts),
                _ => {}
            }
        }
    }
    let sel = buf.selection();
    let r = sel.range();
    let mut titles = Vec::new();
    each_block(&doc.blocks, &mut |b| {
        if let BlockKind::Container { title: Some(t), .. } = &b.kind {
            titles.push(t.span.clone());
        }
    });
    let mut cuts = Vec::new();
    each_inlines(&doc.blocks, &mut |inlines| {
        let in_title = inlines.first().is_some_and(|i| titles.iter().any(|t| t.contains(&i.span.start)));
        visit(st.text(), inlines, &r, in_title, &mut cuts)
    });
    cuts.retain(|c| !c.is_empty());
    if cuts.is_empty() {
        return buf.edit(st);
    }
    cuts.sort_by_key(|c| c.start);
    let src = buf.text();
    let (start, end) = (cuts[0].start, cuts.iter().map(|c| c.end).max().unwrap_or(0));
    let mut out = String::new();
    let mut prev = start;
    for c in &cuts {
        out.push_str(&src[prev..c.start.max(prev)]);
        prev = prev.max(c.end);
    }
    out.push_str(&src[prev..end]);
    // Positions move back by what was cut before them; one inside a cut
    // goes to where it was.
    let map = |p: usize| p - cuts.iter().map(|c| p.min(c.end).saturating_sub(c.start)).sum::<usize>();
    let new_sel = Selection::new(map(sel.anchor), map(sel.head));
    buf.replace_with_selection(start..end, &out, new_sel, EditKind::Other);
    buf.edit(st)
}

/// The lines `sel` touches, to select; when it holds whole lines already,
/// those and the next.
pub fn line_range(src: &str, sel: Selection) -> Range<usize> {
    let r = sel.range();
    let (start, end) = (line_start(src, r.start), line_end(src, r.end));
    if !r.is_empty() && r == (start..end) && end < src.len() {
        return start..line_end(src, end + 1);
    }
    start..end
}

/// The word at `pos` (letters, digits and `_`), if any.
pub fn word_range(src: &str, pos: usize) -> Option<Range<usize>> {
    use crate::find::is_word_char;
    let start = src[..pos].char_indices().rev().take_while(|(_, c)| is_word_char(*c)).last().map_or(pos, |(i, _)| i);
    let end = src[pos..].char_indices().find(|(_, c)| !is_word_char(*c)).map_or(src.len(), |(i, _)| pos + i);
    (start < end).then_some(start..end)
}

/// A marker that starts the lines of a block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineMarker {
    Quote,
    Bullet,
    Numbered,
    Task,
}

/// The list marker at the start of `line` (after its indentation): its
/// kind and length, the space after it included.
fn list_marker(line: &str) -> Option<(LineMarker, usize)> {
    let b = line.as_bytes();
    if matches!(b.first(), Some(b'-' | b'*' | b'+')) && b.get(1) == Some(&b' ') {
        let task = b.len() >= 6 && b[2] == b'[' && matches!(b[3], b' ' | b'x' | b'X') && b[4] == b']' && b[5] == b' ';
        return Some(if task { (LineMarker::Task, 6) } else { (LineMarker::Bullet, 2) });
    }
    let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
    ((1..=9).contains(&digits) && matches!(b.get(digits), Some(b'.' | b')')) && b.get(digits + 1) == Some(&b' '))
        .then_some((LineMarker::Numbered, digits + 2))
}

/// Starts each line the selection touches with `marker`: a quote, or a
/// list's marker in place of any other. When every line has it already,
/// takes it off instead. Blank lines stay blank, except inside a quote.
pub fn toggle_line_marker(st: &State, marker: LineMarker) -> Edit {
    let mut buf = Scratch::new(st);
    let src = buf.text();
    let sel = buf.selection();
    let r = sel.range();
    let start = line_start(src, r.start);
    // A selection ending at a line's start does not take that line.
    let last = if r.end > r.start && src[..r.end].ends_with('\n') { r.end - 1 } else { r.end };
    let end = line_end(src, last);
    // Each line: where it starts, the old prefix's length, the new prefix.
    let mut lines: Vec<(usize, usize, String)> = Vec::new();
    let mut at = start;
    for line in src[start..end].split('\n') {
        lines.push((at, 0, String::new()));
        at += line.len() + 1;
    }
    let text = |ls: usize| &src[ls..line_end(src, ls)];
    let filled: Vec<usize> = (0..lines.len()).filter(|&i| !text(lines[i].0).trim().is_empty()).collect();
    if filled.is_empty() {
        return buf.edit(st);
    }
    let has = |line: &str| match marker {
        LineMarker::Quote => line.starts_with('>'),
        m => list_marker(line.trim_start()).is_some_and(|(k, _)| k == m),
    };
    let remove = filled.iter().all(|&i| has(text(lines[i].0)));
    let mut number = 0;
    for (i, (ls, old, new)) in lines.iter_mut().enumerate() {
        let line = text(*ls);
        let blank = line.trim().is_empty();
        if marker == LineMarker::Quote {
            if remove {
                *old = if line.starts_with("> ") { 2 } else { usize::from(line.starts_with('>')) };
            } else if !blank {
                *new = "> ".to_owned();
            } else if filled.first().is_some_and(|&f| f < i) && filled.last().is_some_and(|&l| l > i) {
                *new = ">".to_owned();
            }
            continue;
        }
        if blank {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        let current = list_marker(&line[indent..]).map_or(0, |(_, n)| n);
        *ls += indent;
        *old = current;
        if !remove {
            number += 1;
            *new = match marker {
                LineMarker::Bullet => "- ".to_owned(),
                LineMarker::Task => "- [ ] ".to_owned(),
                _ => format!("{number}. "),
            };
        }
    }
    let out = reprefixed(src, start..end, &lines);
    let new_sel = Selection::new(moved(&lines, sel.anchor), moved(&lines, sel.head));
    buf.replace_with_selection(start..end, &out, new_sel, EditKind::Other);
    buf.edit(st)
}

/// Checks the task box in `marker` (a list item's marker), or unchecks it
/// if checked. The selection is kept, mapped through the change.
pub fn toggle_task(st: &State, marker: Range<usize>) -> Option<Edit> {
    let text = st.text().get(marker.clone())?;
    let at = marker.start + text.find('[')? + 1;
    let mark = match st.text().as_bytes().get(at)? {
        b' ' => "x",
        b'x' => " ",
        _ => return None,
    };
    let change = Change::keeping(st, vec![Replace { range: at..at + 1, text: mark.to_owned() }]).ok()?;
    Some(Edit { change, kind: EditKind::Other })
}

/// `src[range]` with each of `lines`' old prefix, `(start, old length,
/// new prefix)`, in order, replaced by its new one.
fn reprefixed(src: &str, range: Range<usize>, lines: &[(usize, usize, String)]) -> String {
    let mut out = String::new();
    let mut prev = range.start;
    for (ls, old, new) in lines {
        out.push_str(&src[prev..*ls]);
        out.push_str(new);
        prev = ls + old;
    }
    out.push_str(&src[prev..range.end]);
    out
}

/// Where `p` goes when `lines`' prefixes are replaced: it moves with its
/// line's prefix, and from inside an old prefix to the end of the new one.
fn moved(lines: &[(usize, usize, String)], p: usize) -> usize {
    let mut delta = 0isize;
    for (ls, old, new) in lines {
        if p < *ls {
            break;
        }
        if p < ls + old {
            return (*ls as isize + delta) as usize + new.len();
        }
        delta += new.len() as isize - *old as isize;
    }
    (p as isize + delta) as usize
}

/// Inserts text at the caret as one undo step, normalizing line endings.
/// A URL pasted over selected text links that text instead.
/// Moves the lines the selection touches above the line before them (`up`)
/// or below the line after, keeping them selected. False at the edge.
pub fn move_lines(st: &State, up: bool) -> Option<Edit> {
    let mut buf = Scratch::new(st);
    let src = buf.text();
    let sel = buf.selection();
    let r = sel.range();
    let start = src[..r.start].rfind('\n').map_or(0, |i| i + 1);
    // A selection ending at a line's start does not take that line.
    let last = if r.end > r.start && src[..r.end].ends_with('\n') { r.end - 1 } else { r.end };
    let end = src[last..].find('\n').map_or(src.len(), |i| last + i);
    let lines = src[start..end].to_owned();
    let (range, text, shift, other) = if up {
        if start == 0 {
            return None;
        }
        let above = src[..start - 1].rfind('\n').map_or(0, |i| i + 1);
        let prev = &src[above..start - 1];
        (above..end, format!("{lines}\n{prev}"), -((start - above) as isize), prev)
    } else {
        if end == src.len() {
            return None;
        }
        let below = src[end + 1..].find('\n').map_or(src.len(), |i| end + 1 + i);
        let next = &src[end + 1..below];
        (start..below, format!("{next}\n{lines}"), (below - end) as isize, next)
    };
    // A table's header stays above its `|---|` line.
    if is_delimiter_row(other) || lines.lines().any(is_delimiter_row) {
        return None;
    }
    // A selection ending at the next line's start keeps ending at the start
    // of the line after the moved ones (that line itself doesn't move).
    let len = src.len();
    let shifted = |p: usize| p.saturating_add_signed(shift);
    let moved = |p: usize| if p <= end { shifted(p) } else { (shifted(end) + 1).min(len) };
    let after = Selection::new(moved(sel.anchor), moved(sel.head));
    buf.replace_with_selection(range, &text, after, EditKind::Other);
    Some(buf.edit(st))
}

/// Moves the section holding the caret (its heading and all up to the
/// next heading of its level or above) before the previous section of its
/// level (`up`) or after the next, never out of its parent. The caret moves
/// with it. False when there is no such section.
pub fn move_section(st: &State, up: bool) -> Option<Edit> {
    let mut buf = Scratch::new(st);
    let doc = st.analysis().document();
    let src = buf.text();
    let caret = buf.selection().head;
    let heads: Vec<(usize, u8)> = doc
        .blocks
        .iter()
        .filter_map(|b| match &b.kind {
            BlockKind::Heading { level, .. } => Some((b.span.start, *level)),
            _ => None,
        })
        .collect();
    let i = heads.iter().rposition(|&(at, _)| at <= caret)?;
    let level = heads[i].1;
    // Where the section starting at heading `j` ends.
    let end = |j: usize| heads[j + 1..].iter().find(|h| h.1 <= heads[j].1).map_or(src.len(), |h| h.0);
    let (first, second) = if up {
        let p = heads[..i].iter().rposition(|h| h.1 <= level)?;
        if heads[p].1 != level {
            return None;
        }
        (p, i)
    } else {
        let e = end(i);
        let n = heads.iter().position(|h| h.0 == e)?;
        if heads[n].1 != level {
            return None;
        }
        (i, n)
    };
    let (a, b, stop) = (heads[first].0, heads[second].0, end(second));
    let (mut later, mut earlier) = (src[b..stop].to_owned(), src[a..b].to_owned());
    // The document's last section may end without a blank line: give it
    // one, and end the document as it ended before.
    if !later.ends_with("\n\n") {
        let newlines = |s: &str| s.len() - s.trim_end_matches('\n').len();
        let at_end = newlines(&later);
        later.truncate(later.len() - at_end);
        later.push_str("\n\n");
        earlier.truncate(earlier.len() - newlines(&earlier));
        earlier.push_str(&"\n".repeat(at_end));
    }
    // Its offset in its own section, which may have lost blank lines at its
    // end (a caret on one stays at the section's end, inside the text).
    let caret = if up { a + (caret - b).min(later.len()) } else { a + later.len() + (caret - a).min(earlier.len()) };
    let text = format!("{later}{earlier}");
    buf.replace_with_selection(a..stop, &text, Selection::caret(caret), EditKind::Other);
    Some(buf.edit(st))
}

/// Moves the section whose heading starts at `from` (with its subsections)
/// to just before the heading starting at `to`, or to the end when `to` is
/// the text's length: an outline dragged into a new order. The caret goes
/// to the moved heading. False when `from` is no heading or `to` lies in
/// the section itself.
pub fn move_section_to(st: &State, from: usize, to: usize) -> Option<Edit> {
    let mut buf = Scratch::new(st);
    let doc = st.analysis().document();
    let src = buf.text();
    let heads: Vec<(usize, u8)> = doc
        .blocks
        .iter()
        .filter_map(|b| match &b.kind {
            BlockKind::Heading { level, .. } => Some((b.span.start, *level)),
            _ => None,
        })
        .collect();
    let i = heads.iter().position(|h| h.0 == from)?;
    let end = heads[i + 1..].iter().find(|h| h.1 <= heads[i].1).map_or(src.len(), |h| h.0);
    if (from..=end).contains(&to) || !(to == src.len() || heads.iter().any(|h| h.0 == to)) {
        return None;
    }
    let newlines = |s: &str| s.len() - s.trim_end_matches('\n').len();
    let section = src[from..end].trim_end_matches('\n');
    let mut out = String::with_capacity(src.len() + 2);
    let caret;
    if to < from {
        out.push_str(&src[..to]);
        caret = out.len();
        out.push_str(section);
        out.push_str("\n\n");
        out.push_str(&src[to..from]);
        out.push_str(&src[end..]);
    } else {
        out.push_str(&src[..from]);
        out.push_str(&src[end..to]);
        if to == src.len() {
            out.truncate(out.trim_end_matches('\n').len());
            out.push_str("\n\n");
        }
        caret = out.len();
        out.push_str(section);
        out.push_str(if to == src.len() { "" } else { "\n\n" });
        out.push_str(&src[to..]);
    }
    // End the text as it ended before.
    out.truncate(out.trim_end_matches('\n').len());
    out.push_str(&"\n".repeat(newlines(src)));
    buf.replace_with_selection(0..src.len(), &out, Selection::caret(caret), EditKind::Other);
    Some(buf.placed(st))
}

/// Whether `line` is a table's `| --- | :-: |` line.
fn is_delimiter_row(line: &str) -> bool {
    let t = line.trim();
    t.contains('|')
        && t.contains('-')
        && t.split('|').all(|c| {
            let c = c.trim();
            c.chars().all(|ch| matches!(ch, '-' | ':')) && (c.is_empty() || c.contains('-'))
        })
}

fn parentheses_pair_up(s: &str) -> bool {
    let mut open = 0_usize;
    for c in s.bytes() {
        match c {
            b'(' => open += 1,
            b')' if open == 0 => return false,
            b')' => open -= 1,
            _ => {}
        }
    }
    open == 0
}

/// Brackets typed in pairs.
const PAIRS: [(char, char); 3] = [('(', ')'), ('[', ']'), ('{', '}')];

/// Markers that wrap a one-line selection typed over it: twice for bold,
/// strike or highlight.
const MARKS: [char; 5] = ['*', '`', '~', '=', '$'];

/// Types a bracket the way editors pair them: an opener, or a Rin
/// marker, over a one-line selection wraps it; an opener before whitespace, a closer or the end
/// adds its closer; a closer just before the same closer, left open on its
/// line, steps over it. False when `text` is not handled here.
pub fn type_bracket(st: &State, text: &str) -> Option<Edit> {
    let mut buf = Scratch::new(st);
    let mut chars = text.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else { return None };
    let sel = buf.selection().range();
    let src = buf.text();
    let after = src[sel.end..].chars().next();
    if MARKS.contains(&c) && !sel.is_empty() && !src[sel.clone()].contains('\n') {
        let wrapped = format!("{c}{}{c}", &src[sel.clone()]);
        let inside = Selection::new(sel.start + 1, sel.end + 1);
        buf.replace_with_selection(sel, &wrapped, inside, EditKind::Other);
        return Some(buf.edit(st));
    }
    if let Some(&(open, close)) = PAIRS.iter().find(|p| p.0 == c) {
        if !sel.is_empty() {
            let inner = &src[sel.clone()];
            if inner.contains('\n') {
                return None;
            }
            let wrapped = format!("{open}{inner}{close}");
            let inside = Selection::new(sel.start + 1, sel.end + 1);
            buf.replace_with_selection(sel, &wrapped, inside, EditKind::Other);
            return Some(buf.edit(st));
        }
        if after.is_none_or(|a| a.is_whitespace() || PAIRS.iter().any(|p| p.1 == a)) {
            let caret = Selection::caret(sel.start + 1);
            buf.replace_with_selection(sel, &format!("{open}{close}"), caret, EditKind::Typing);
            return Some(buf.edit(st));
        }
        return None;
    }
    let &(open, close) = PAIRS.iter().find(|p| p.1 == c)?;
    if !sel.is_empty() || after != Some(close) {
        return None;
    }
    let line = &src[src[..sel.start].rfind('\n').map_or(0, |i| i + 1)..sel.start];
    if line.matches(open).count() <= line.matches(close).count() {
        return None;
    }
    buf.set_selection(Selection::caret(sel.start + 1));
    Some(buf.edit(st))
}

/// Backspace between an empty pair of brackets removes both. False when
/// the caret is not there.
pub fn delete_pair(st: &State) -> Option<Edit> {
    let mut buf = Scratch::new(st);
    let sel = buf.selection();
    if !sel.is_empty() {
        return None;
    }
    let (src, at) = (buf.text(), sel.head);
    let before = src[..at].chars().next_back();
    let after = src[at..].chars().next();
    if !PAIRS.iter().any(|&(o, c)| before == Some(o) && after == Some(c)) {
        return None;
    }
    buf.replace(at - 1..at + 1, "", EditKind::Deleting);
    Some(buf.edit(st))
}

/// Enter at the end of a line opening a code block, a formula or a
/// callout of a known kind, when the closer missing is one of its kind: a
/// line for its content, with the caret, and its closer, `@end(name)` for
/// its `@name(…)`. Before the `)` of a `@code(…)`, as after it. `None`
/// elsewhere.
///
/// The block left open need not be the one opened there: a command
/// block's opener closes nothing, so one opened above another of its kind
/// holds that one's opener, to its closer, and is closed. A closed block
/// holding more is left as it is.
pub fn close_block(st: &State) -> Option<Edit> {
    use rinc::scope::ScopeKind;
    let sel = st.selection();
    if !sel.is_empty() {
        return None;
    }
    let (a, caret) = (st.analysis(), sel.head);
    let (src, scopes) = (a.text(), a.scopes());
    let (ls, le) = (line_start(src, caret), line_end(src, caret));
    let caret = past_code_opener(a, caret);
    if !src[caret..le].trim().is_empty() {
        return None;
    }
    // A block scope's content starts on the line after its opener, or at
    // the end of its line when none is its.
    let from = scopes.partition_point(|s| s.content.start < le);
    let opened = scopes[from..].iter().take_while(|s| s.content.start <= le + 1).find(|s| s.open.start == ls)?;
    let known = match opened.kind {
        ScopeKind::CodeBlock | ScopeKind::MathBlock => true,
        ScopeKind::Container => is_known_container(&a.document().blocks, ls),
        _ => false,
    };
    let ended_by_its_parent = opened.is_unclosed() && opened.end() < src.len();
    let missing = ended_by_its_parent || innermost_open_block(scopes, src.len()).is_some_and(|s| s.kind == opened.kind);
    let empty_or_open = opened.is_unclosed() || src[opened.content.clone()].trim().is_empty();
    if !known || !missing || !empty_or_open {
        return None;
    }
    // Its opener is `@name`, and its closer `@end(name)`.
    let closer = format!("@end({})", &src[opened.open.start + 1..opened.open.end]);
    let mut buf = Scratch::new(st);
    let closed = format!("\n\n{closer}");
    buf.replace_with_selection(caret..le, &closed, Selection::caret(caret + 1), EditKind::Other);
    Some(buf.edit(st))
}

/// Where Enter at `caret` goes on from: after the `)` ending a code
/// block's `@code(…)` and its line, from just before it, where Insert,
/// completion and a typed `(` leave the caret; else `caret`.
fn past_code_opener(a: &rinc::Analysis, caret: usize) -> usize {
    use rinc::commands::{Syntax, line_command};
    let src = a.text();
    let (ls, le) = (line_start(src, caret), line_end(src, caret));
    let in_args = a.scopes()[a.scope_at(caret)].kind == rinc::scope::ScopeKind::BlockArguments;
    let code = line_command(&src[ls..]).is_some_and(|c| c.syntax == Syntax::Language);
    if in_args && code && src[caret..le].trim_end() == ")" { caret + 1 } else { caret }
}

/// Whether the container starting at `at` is of a kind Rin has.
fn is_known_container(blocks: &[Block], at: usize) -> bool {
    let mut known = false;
    each_block(blocks, &mut |b| {
        if let BlockKind::Container { kind, .. } = &b.kind
            && b.span.start == at
        {
            known = kind.is_some();
        }
    });
    known
}

/// The innermost block scope left open to `end`, the end of the text, whose
/// closer is the one missing there. It holds every scope after it: so it
/// is the last scope, or one holding it.
fn innermost_open_block(scopes: &[rinc::scope::Scope], end: usize) -> Option<&rinc::scope::Scope> {
    std::iter::successors(Some(scopes.len() - 1), |&id| scopes[id].parent)
        .map(|id| &scopes[id])
        .find(|s| s.kind.class() == rinc::scope::Class::Block && s.is_unclosed() && s.end() == end)
}

pub fn paste(st: &State, text: &str) -> Edit {
    let mut buf = Scratch::new(st);
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let r = buf.selection().range();
    let selected = &buf.text()[r.clone()];
    if !selected.is_empty() && !selected.contains('\n') && is_url(text.trim()) {
        let link = format!("[{selected}]({})", text.trim());
        let caret = r.start + link.len();
        buf.replace_with_selection(r, &link, Selection::caret(caret), EditKind::Other);
        return buf.edit(st);
    }
    buf.replace(r, &text, EditKind::Other);
    buf.edit(st)
}

/// A single web or mail address that a link holds as it is.
fn is_url(s: &str) -> bool {
    let rest = ["https://", "http://", "mailto:"].iter().find_map(|p| s.strip_prefix(p));
    rest.is_some_and(|r| {
        !r.is_empty() && !r.contains(char::is_whitespace) && !r.contains(['\\', '<', '>']) && parentheses_pair_up(r)
    })
}

/// Inserts `text` as a block of its own: on the caret's line when that line
/// is blank, otherwise after the top-level block holding the caret, with
/// blank lines around it as needed. The caret ends after it.
pub fn insert_block(st: &State, text: &str) -> Edit {
    insert_block_selecting(st, text, text.len()..text.len())
}

/// Like `insert_block`, but selects `sel` (offsets within `text`) after.
pub fn insert_block_selecting(st: &State, text: &str, sel: Range<usize>) -> Edit {
    let mut buf = Scratch::new(st);
    let doc = st.analysis().document();
    let src = buf.text();
    let caret = buf.selection().range().end;
    let (ls, le) = (line_start(src, caret), line_end(src, caret));
    let (start, end) = if src[ls..le].trim().is_empty() {
        (ls, le)
    } else {
        let after_front_matter = doc.front_matter.as_ref().map_or(0, |f| f.span.end);
        let block_end =
            doc.blocks.iter().find(|b| b.span.start <= caret && caret <= b.span.end).map_or(le, |b| b.span.end);
        let p = if caret < after_front_matter { after_front_matter } else { block_end };
        (p, p)
    };
    let (before, after) = (&src[..start], &src[end..]);
    let prefix = if before.is_empty() || before.ends_with("\n\n") {
        ""
    } else if before.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    let suffix = if after.is_empty() || after.starts_with("\n\n") {
        ""
    } else if after.starts_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    let at = start + prefix.len();
    buf.replace_with_selection(
        start..end,
        &format!("{prefix}{text}{suffix}"),
        Selection::new(at + sel.start, at + sel.end),
        EditKind::Other,
    );
    buf.edit(st)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ctx {
    Code,
    Math,
    Table,
    /// Inside a paragraph that belongs to a list item or quote, which the
    /// line-based handling already covers.
    Continuation,
    /// In the text of a definition list's definition.
    Definition,
}

/// What kind of block the caret is in, innermost first.
fn context(blocks: &[Block], caret: usize) -> Option<Ctx> {
    for b in blocks {
        if !(b.span.start <= caret && caret <= b.span.end) {
            continue;
        }
        return match &b.kind {
            BlockKind::CodeBlock { .. } if caret > b.span.start => Some(Ctx::Code),
            BlockKind::MathBlock { .. } if caret > b.span.start => Some(Ctx::Math),
            BlockKind::Table(_) => Some(Ctx::Table),
            BlockKind::Quote(inner) => context(inner, caret).or(Some(Ctx::Continuation)),
            BlockKind::Container { blocks, .. } | BlockKind::FootnoteDef { blocks, .. } => context(blocks, caret),
            BlockKind::List(l) => l
                .items
                .iter()
                .find(|i| i.span.start <= caret && caret <= i.span.end)
                .and_then(|i| context(&i.blocks, caret))
                .or(Some(Ctx::Continuation)),
            BlockKind::DefList(items) => (items.iter().flat_map(|it| &it.defs))
                .find(|d| d.span.start <= caret && caret <= d.span.end)
                .map(|d| context(&d.blocks, caret).unwrap_or(Ctx::Definition)),
            _ => None,
        };
    }
    None
}

/// A definition's `: ` (and any indentation before it) starting `line`.
fn definition_prefix(line: &str) -> Option<&str> {
    let lead = line.len() - line.trim_start_matches(' ').len();
    let rest = line[lead..].strip_prefix(':')?;
    let ws = rest.len() - rest.trim_start_matches([' ', '\t']).len();
    (lead <= 3 && ws > 0).then(|| &line[..lead + 1 + ws])
}

fn line_start(src: &str, pos: usize) -> usize {
    src[..pos].rfind('\n').map_or(0, |p| p + 1)
}

fn line_end(src: &str, pos: usize) -> usize {
    src[pos..].find('\n').map_or(src.len(), |p| pos + p)
}

struct ListLine<'a> {
    /// Byte offset of the item content (after marker and task box).
    content: usize,
    marker: &'a str,
    task: bool,
}

impl ListLine<'_> {
    fn next_marker(&self) -> String {
        let task = if self.task { "[ ] " } else { "" };
        let m = self.marker;
        if let Some(num) = m.strip_suffix('.') {
            let delim = &m[num.len()..];
            let n: u64 = num.parse().unwrap_or(1);
            format!("{}{delim} {task}", n + 1)
        } else {
            format!("{m} {task}")
        }
    }
}

fn list_line(line: &str) -> Option<ListLine<'_>> {
    // As rinc reads an item: `- `, or up to 9 digits and `. `, starting
    // the line; or the marker alone.
    let marker_len = if line.starts_with('-') {
        1
    } else {
        let digits = line.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 || digits > 9 || !line[digits..].starts_with('.') {
            return None;
        }
        digits + 1
    };
    let after = &line[marker_len..];
    if !(after.trim_end().is_empty() || after.starts_with(' ')) {
        return None;
    }
    let marker = &line[..marker_len];
    // `---` is a rule, not an item.
    if line.trim_end() == "---" {
        return None;
    }
    let mut content = marker_len + usize::from(after.starts_with(' '));
    let mut task = false;
    for pat in ["[ ] ", "[x] "] {
        if line[content..].starts_with(pat) {
            content += pat.len();
            task = true;
            break;
        }
    }
    Some(ListLine { content, marker, task })
}

/// The quote marker starting `line`, as the next line repeats it (`> `,
/// even after a lone `>`), and its length in `line`.
fn quote_prefix(line: &str) -> Option<(String, usize)> {
    let rest = line.strip_prefix('>')?;
    Some(("> ".to_owned(), 1 + usize::from(rest.starts_with(' '))))
}

/// Tab in a table: selects the next cell's text (the previous one with
/// `back`); past the last cell, adds a row. False outside tables.
fn table_tab(buf: &mut Scratch, doc: &Document, back: bool) -> bool {
    let caret = buf.selection().head;
    let Some(t) = doc.blocks.iter().find_map(|b| match &b.kind {
        BlockKind::Table(t) if b.span.start <= caret && caret <= b.span.end => Some(t),
        _ => None,
    }) else {
        return false;
    };
    let cells: Vec<&Cell> = t.header.iter().chain(t.rows.iter().flatten()).collect();
    // The cell the caret is in: the last one starting at or before it.
    let current = cells.iter().rposition(|c| c.span.start <= caret).unwrap_or(0);
    let target = if back { current.checked_sub(1) } else { Some(current + 1) };
    match target.map(|i| cells.get(i)) {
        Some(Some(c)) if c.span.is_empty() => {
            // An empty cell: one space after its opening pipe.
            let src = buf.text().as_bytes();
            let p = c.span.start;
            let spaces = src[..p].iter().rev().take_while(|&&b| b == b' ').count();
            buf.set_selection(Selection::caret(p - spaces.saturating_sub(1)));
        }
        Some(Some(c)) => buf.set_selection(Selection::new(c.span.start, c.span.end)),
        // Past the last cell: a new row.
        Some(None) => {
            let src = buf.text();
            let end = line_end(src, cells[cells.len() - 1].span.end);
            let row = format!("\n| {} |", vec![""; t.aligns.len()].join(" | "));
            buf.replace_with_selection(end..end, &row, Selection::caret(end + 3), EditKind::Other);
        }
        // Before the first cell: stay.
        None => {}
    }
    true
}

/// Starts the document with front matter (title, author and `date`) and
/// puts the caret at the title. When it has front matter already, selects
/// its title value instead (or the end of its first line without one).
pub fn document_info(st: &State, date: &str) -> Edit {
    let mut buf = Scratch::new(st);
    let doc = st.analysis().document();
    let src = buf.text();
    if let Some(fm) = &doc.front_matter {
        let block = &src[fm.span.clone()];
        let sel = block
            .find("\ntitle:")
            .map(|i| {
                let start = fm.span.start + i + "\ntitle:".len();
                let end = line_end(src, start);
                let lead = src[start..end].len() - src[start..end].trim_start().len();
                (start + lead, end)
            })
            .unwrap_or_else(|| {
                let p = fm.span.start + 3;
                (p, p)
            });
        buf.set_selection(Selection::new(sel.0, sel.1));
        return buf.edit(st);
    }
    let head = format!("---\ntitle: \nauthor: \ndate: {date}\n---\n");
    let gap = if src.is_empty() || src.starts_with('\n') { "" } else { "\n" };
    let caret = "---\ntitle: ".len();
    buf.replace_with_selection(0..0, &format!("{head}{gap}"), Selection::caret(caret), EditKind::Other);
    buf.edit(st)
}

/// The `:shortcode` being typed that ends at `caret`, colon included, at
/// least two characters after the colon: where completing an emoji would
/// go. Not in code, math or the front matter, nor after a letter or digit
/// (`10:30`, `a:b`).
pub fn emoji_prefix(a: &rinc::Analysis, caret: usize) -> Option<Range<usize>> {
    if in_literal(a, caret) {
        return None;
    }
    let src = a.text();
    let b = src.as_bytes();
    let code =
        b[..caret].iter().rev().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'+' | b'-')).count();
    let colon = (caret - code).checked_sub(1)?;
    // A colon first: only then is `colon` sure to start a character.
    if code < 2 || b[colon] != b':' {
        return None;
    }
    let before = src[..colon].chars().next_back();
    before.is_none_or(|c| !c.is_alphanumeric() && c != ':').then_some(colon..caret)
}

/// Each run of inlines in `blocks`: paragraphs, headings, titles, cells.
pub(crate) fn each_inlines<'a>(blocks: &'a [Block], f: &mut dyn FnMut(&'a [Inline])) {
    for b in blocks {
        match &b.kind {
            BlockKind::Paragraph(i) | BlockKind::Heading { content: i, .. } => f(i),
            BlockKind::Quote(bs) | BlockKind::FootnoteDef { blocks: bs, .. } => each_inlines(bs, f),
            BlockKind::Container { title, blocks: bs, .. } => {
                if let Some(title) = title {
                    f(&title.content);
                }
                each_inlines(bs, f);
            }
            BlockKind::List(l) => l.items.iter().for_each(|it| each_inlines(&it.blocks, f)),
            BlockKind::DefList(items) => {
                items.iter().flat_map(rinc::ast::DefItem::parts).for_each(|bs| each_inlines(bs, f))
            }
            BlockKind::Table(t) => {
                t.header.iter().chain(t.rows.iter().flatten()).for_each(|c| f(&c.content));
                if let Some(c) = &t.caption {
                    f(c);
                }
            }
            _ => {}
        }
    }
}

/// A deletion of `range` widened over the markers of any styled text,
/// code, formula or link whose text it all deletes, so no empty `****`
/// or `$$` is left behind (the markers are hidden, so the browser deletes
/// only the text it shows).
pub fn widen_deletion(doc: &Document, range: Range<usize>) -> Range<usize> {
    fn content(i: &Inline) -> Option<Range<usize>> {
        match &i.kind {
            InlineKind::Code { content, .. } | InlineKind::Math { content, .. } => Some(content.clone()),
            InlineKind::Emph(c)
            | InlineKind::Strong(c)
            | InlineKind::Strike(c)
            | InlineKind::Highlight(c)
            | InlineKind::Sub(c)
            | InlineKind::Sup(c)
            | InlineKind::Color { children: c, .. }
            | InlineKind::Link { children: c, .. } => match (c.first(), c.last()) {
                (Some(first), Some(last)) => Some(first.span.start..last.span.end),
                _ => {
                    let mid = (i.span.start + i.span.end) / 2;
                    Some(mid..mid)
                }
            },
            _ => None,
        }
    }
    fn widen(inl: &[Inline], r: &mut Range<usize>) {
        for i in inl {
            widen(i.children(), r);
            if let Some(c) = content(i)
                && r.start <= c.start
                && c.end <= r.end
                && r.start <= i.span.end
                && i.span.start <= r.end
            {
                r.start = r.start.min(i.span.start);
                r.end = r.end.max(i.span.end);
            }
        }
    }
    let mut r = range;
    loop {
        let before = r.clone();
        each_inlines(&doc.blocks, &mut |inl| widen(inl, &mut r));
        if r == before {
            return r;
        }
    }
}

/// Drops the text at `from` at `to`: moves it, or copies it with `copy`,
/// as one undo step, and selects it there. Dragged words take a space
/// along and get one where they land, as in other Mac text views.
pub fn move_text(st: &State, from: Range<usize>, to: usize, copy: bool) -> Edit {
    let mut buf = Scratch::new(st);
    let doc = st.analysis().document();
    let from = widen_deletion(doc, from);
    let src = buf.text();
    if from.is_empty() || (!copy && from.start <= to && to <= from.end) {
        return buf.placed(st);
    }
    let moved = &src[from.clone()];
    let words = is_words(moved);
    // What leaves: the text, and a space it would leave doubled.
    let mut cut = from.clone();
    if words && !copy {
        let before = src[..cut.start].chars().next_back();
        let after = src[cut.end..].chars().next();
        let ends = |c: Option<char>| c.is_none_or(|c| c == '\n' || ".,;:!?)".contains(c));
        if before == Some(' ') && (after == Some(' ') || ends(after)) {
            cut.start -= 1;
        } else if after == Some(' ') && (before.is_none() || before == Some('\n')) {
            cut.end += 1;
        }
    }
    let (put, lead, trail) = spaced(src, to, moved);
    let (range, text, start) = if copy {
        (to..to, put.clone(), to + lead)
    } else if to > from.end {
        (cut.start..to, format!("{}{put}", &src[cut.end..to]), cut.start + (to - cut.end) + lead)
    } else {
        (to..cut.end, format!("{put}{}", &src[to..cut.start]), to + lead)
    };
    let sel = Selection::new(start, start + put.len() - lead - trail);
    buf.replace_with_selection(range, &text, sel, EditKind::Other);
    buf.placed(st)
}

/// Text dropped from elsewhere at `to`, spaced from the words it lands
/// against when it is words itself, and selected.
pub fn drop_text(st: &State, to: usize, text: &str) -> Edit {
    let mut buf = Scratch::new(st);
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let (put, lead, trail) = spaced(buf.text(), to, &text);
    let start = to + lead;
    buf.replace_with_selection(to..to, &put, Selection::new(start, start + put.len() - lead - trail), EditKind::Other);
    buf.placed(st)
}

/// Words on one line, as a drag of them gets spaced.
fn is_words(text: &str) -> bool {
    let wordish = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || "*_~=`$".contains(c));
    !text.contains('\n') && wordish(text.chars().next()) && wordish(text.chars().last())
}

/// `text` to put at `to`, with a space before and after where it would
/// otherwise run into a word, and how many it got on each side.
fn spaced(src: &str, to: usize, text: &str) -> (String, usize, usize) {
    let mut put = text.to_owned();
    let (mut lead, mut trail) = (0, 0);
    if is_words(text) {
        if src[..to].chars().next_back().is_some_and(char::is_alphanumeric) {
            put.insert(0, ' ');
            lead = 1;
        }
        if src[to..].chars().next().is_some_and(char::is_alphanumeric) {
            put.push(' ');
            trail = 1;
        }
    }
    (put, lead, trail)
}

/// Ctrl+K: deletes the selection, or to the end of the line (its line
/// break, when the caret is already there), and returns what it deleted
/// for Ctrl+Y.
pub fn kill_line(st: &State) -> (Edit, String) {
    let mut buf = Scratch::new(st);
    let doc = st.analysis().document();
    let sel = buf.selection();
    let src = buf.text();
    let range = if sel.is_empty() {
        let end = line_end(src, sel.head);
        if end == sel.head { sel.head..(end + 1).min(src.len()) } else { sel.head..end }
    } else {
        sel.range()
    };
    let range = widen_deletion(doc, range);
    let killed = src[range.clone()].to_owned();
    if !range.is_empty() {
        let start = range.start;
        buf.replace_with_selection(range, "", Selection::caret(start), EditKind::Other);
    }
    (buf.edit(st), killed)
}

/// The language being named in the `@code(…)` opening a code block, as
/// far as `caret`, which ends it: what is typed of it so far.
pub fn code_language_prefix(a: &rinc::Analysis, caret: usize) -> Option<Range<usize>> {
    use rinc::commands::{Syntax, line_command};
    use rinc::inline::is_label_byte;
    let src = a.text();
    let args = &a.scopes()[a.scope_at(caret)];
    if args.kind != rinc::scope::ScopeKind::BlockArguments {
        return None;
    }
    let ls = line_start(src, args.open.start);
    let command = line_command(&src[ls..]).filter(|c| c.syntax == Syntax::Language)?;
    let start = caret - src[args.content.start..caret].bytes().rev().take_while(|&c| is_label_byte(c)).count();
    let ends = !src[caret..].bytes().next().is_some_and(is_label_byte);
    let only_space = src[args.content.start..start].bytes().all(|c| matches!(c, b' ' | b'\t' | b'\n'));
    (args.open.start == ls + 1 + command.name.len() && start < caret && ends && only_space).then_some(start..caret)
}

/// Whether `caret` is in code, math or the front matter: text taken as
/// written. Their delimiters' lines are the text around them.
fn in_literal(a: &rinc::Analysis, caret: usize) -> bool {
    use rinc::scope::ScopeKind::*;
    matches!(
        a.scopes()[a.scope_at(caret)].kind,
        FrontMatter | CodeBlock | Code | Math | MathBlock | MathText | MathBrackets | MathGroup | MathArguments
    )
}

/// What a path being typed names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathKind {
    /// A link's destination: a document.
    Document,
    /// An image's.
    Image,
    /// A chart's data file.
    Data,
}

/// The path being typed as a link's destination, right after `](`, or as
/// an image's or a chart's, in the string first in its `@img(…)` or
/// `@chart(…)`, up to `caret` (empty there), outside code and math; and
/// what it names.
pub fn path_prefix(a: &rinc::Analysis, caret: usize) -> Option<(Range<usize>, PathKind)> {
    use rinc::scope::ScopeKind;
    if in_literal(a, caret) {
        return None;
    }
    let (src, scopes) = (a.text(), a.scopes());
    let s = &scopes[a.scope_at(caret)];
    if s.kind == ScopeKind::String
        && let Some(command) = s.parent.map(|p| &scopes[p])
    {
        let kind = match command.kind {
            ScopeKind::Figure => PathKind::Image,
            // A command block's arguments, from its `(`.
            ScopeKind::BlockArguments
                if src[..command.open.start].rsplit('@').next().and_then(rinc::commands::command).map(|c| c.syntax)
                    == Some(rinc::commands::Syntax::Chart) =>
            {
                PathKind::Data
            }
            _ => return None,
        };
        let first = src[command.content.start..s.open.start].trim().is_empty();
        return first.then_some((s.content.start..caret, kind));
    }
    let typed = src[..caret].bytes().rev().take_while(|c| !b" \t\n()[]#<>".contains(c)).count();
    let start = caret - typed;
    src[..start].ends_with("](").then_some((start..caret, PathKind::Document))
}

/// Where the string `caret` is in closes, at its `"`, if it does on its
/// line: `\"` and `\\` in it write a quote and a backslash.
pub fn string_close(src: &str, caret: usize) -> Option<usize> {
    let line = &src[caret..src[caret..].find('\n').map_or(src.len(), |n| caret + n)];
    let mut b = line.bytes().enumerate();
    while let Some((i, c)) = b.next() {
        match c {
            b'"' => return Some(caret + i),
            b'\\' => _ = b.next(),
            _ => {}
        }
    }
    None
}

/// Adds a footnote: a `[^n]` marker after the selection, with `n` the next
/// unused number, and its `[^n]: ` definition at the end of the document,
/// where the caret goes. One undo step.
pub fn insert_footnote(st: &State) -> Edit {
    let mut buf = Scratch::new(st);
    let src = buf.text();
    let n = src
        .match_indices("[^")
        .filter_map(|(i, _)| {
            let rest = &src[i + 2..];
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            (digits > 0 && rest[digits..].starts_with(']')).then(|| rest[..digits].parse::<u64>().ok())?
        })
        .max()
        .map_or(1, |m| m + 1);
    let at = buf.selection().range().end;
    let tail = &src[at..];
    let body = tail.trim_end_matches('\n');
    let text = format!("[^{n}]{body}\n\n[^{n}]: ");
    let caret = at + text.len();
    buf.replace_with_selection(at..src.len(), &text, Selection::caret(caret), EditKind::Other);
    buf.edit(st)
}

/// Lines up the columns of the table holding the caret, as one undo step.
/// False when the caret is in no table, or the table has more cells in a
/// row than columns (formatting would drop them).
pub fn format_table(st: &State) -> Option<Edit> {
    let mut buf = Scratch::new(st);
    format_table_on(&mut buf, st.analysis().document()).then(|| buf.edit(st))
}

/// Lines up the table at `buf`'s caret, `doc` being `buf`'s text analyzed.
fn format_table_on(buf: &mut Scratch, doc: &Document) -> bool {
    let src = buf.text();
    let caret = buf.selection().head;
    let Some((span, t)) = doc.blocks.iter().find_map(|b| match &b.kind {
        BlockKind::Table(t) if b.span.start <= caret && caret <= b.span.end => Some((b.span.clone(), t)),
        _ => None,
    }) else {
        return false;
    };
    let lines: Vec<&str> = src[span.clone()].split('\n').collect();
    let n = 2 + t.rows.len();
    let rows: Vec<&Vec<Cell>> = std::iter::once(&t.header).chain(&t.rows).collect();
    // A row with text after its last column has cells the table drops.
    let line_end = |i: usize| span.start + lines[..=i].iter().map(|l| l.len() + 1).sum::<usize>() - 1;
    for (r, row) in rows.iter().enumerate() {
        let i = if r == 0 { 0 } else { r + 1 };
        let last = row.iter().rfind(|c| !c.span.is_empty()).map_or(0, |c| c.span.end);
        if last > 0 && !src[last..line_end(i)].chars().all(|c| c == '|' || c.is_whitespace()) {
            return false;
        }
    }
    let text = |c: &Cell| &src[c.span.clone()];
    let width = |s: &str| s.chars().count();
    let widths: Vec<usize> =
        (0..t.aligns.len()).map(|c| rows.iter().map(|r| width(text(&r[c]))).max().unwrap_or(0).max(3)).collect();
    let pad = |s: &str, w: usize, align: Align| {
        let gap = w - width(s);
        let (l, r) = match align {
            Align::Right => (gap, 0),
            Align::Center => (gap / 2, gap - gap / 2),
            _ => (0, gap),
        };
        format!("{}{s}{}", " ".repeat(l), " ".repeat(r))
    };
    // Where each cell's text lands, to keep the caret in its cell.
    let mut out = String::new();
    let mut moved: Option<usize> = None;
    for (r, row) in rows.iter().enumerate() {
        out.push_str("| ");
        for (c, cell) in row.iter().enumerate() {
            if c > 0 {
                out.push_str(" | ");
            }
            let padded = pad(text(cell), widths[c], t.aligns[c]);
            let lead = padded.len() - padded.trim_start().len();
            if moved.is_none() && cell.span.start <= caret && caret <= cell.span.end && !cell.span.is_empty() {
                moved = Some(span.start + out.len() + lead + (caret - cell.span.start));
            }
            out.push_str(&padded);
        }
        out.push_str(" |\n");
        // Under the header, even with no rows below it.
        if r == 0 {
            let delims: Vec<String> = t.aligns.iter().zip(&widths).map(|(a, &w)| delimiter(*a, w)).collect();
            out.push_str(&format!("| {} |\n", delims.join(" | ")));
        }
    }
    out.pop();
    let end = line_end(n - 1);
    if src[span.start..end] == out {
        return true;
    }
    // Outside a cell (on a `|`), the same offset into the table, never
    // inside a letter the new spacing moved under it.
    let caret = moved.unwrap_or_else(|| {
        let mut at = (caret - span.start).min(out.len());
        while !out.is_char_boundary(at) {
            at -= 1;
        }
        span.start + at
    });
    buf.replace_with_selection(span.start..end, &out, Selection::caret(caret), EditKind::Other);
    true
}

/// A table as cell texts: the row and column holding the caret, the
/// table's rows (header first) and the column alignments.
struct TableText {
    span: Range<usize>,
    /// Where the header, delimiter and body lines end (the caption is not
    /// included).
    end: usize,
    row: usize,
    col: usize,
    rows: Vec<Vec<String>>,
    aligns: Vec<Align>,
}

fn table_text(buf: &Scratch, doc: &Document) -> Option<TableText> {
    let src = buf.text();
    let caret = buf.selection().head;
    let (span, t) = doc.blocks.iter().find_map(|b| match &b.kind {
        BlockKind::Table(t) if b.span.start <= caret && caret <= b.span.end => Some((b.span.clone(), t)),
        _ => None,
    })?;
    let lines = 2 + t.rows.len();
    let end = span.start + src[span.clone()].split('\n').take(lines).map(|l| l.len() + 1).sum::<usize>() - 1;
    let line = src[span.start..caret.min(end)].matches('\n').count();
    let row = line.saturating_sub(1);
    let cells = if row == 0 { &t.header } else { &t.rows[row - 1] };
    let col = if line == 1 { 0 } else { cells.iter().rposition(|c| c.span.start <= caret).unwrap_or(0) };
    let rows = std::iter::once(&t.header)
        .chain(&t.rows)
        .map(|r| r.iter().map(|c| src[c.span.clone()].to_owned()).collect())
        .collect();
    Some(TableText { end, row, col: col.min(t.aligns.len() - 1), rows, aligns: t.aligns.clone(), span })
}

/// Writes `t` back, lined up, with the caret at the start of cell
/// (`row`, `col`), as one edit to undo.
fn write_table(buf: &mut Scratch, t: &TableText, row: usize, col: usize) {
    let mut out = String::new();
    for (r, cells) in t.rows.iter().enumerate() {
        out.push_str(&format!("| {} |\n", cells.join(" | ")));
        // Under the header, even with no rows below it.
        if r == 0 {
            let d: Vec<String> = t.aligns.iter().map(|a| delimiter(*a, 3)).collect();
            out.push_str(&format!("| {} |\n", d.join(" | ")));
        }
    }
    out.pop();
    // Line it up in a scratch copy, then apply the result once.
    let start = t.span.start;
    let mut tmp = Scratch::of(buf.text().to_owned());
    tmp.replace_with_selection(start..t.end, &out, Selection::caret(start), EditKind::Other);
    let scratch = rinc::analyze(tmp.text());
    format_table_on(&mut tmp, scratch.document());
    let src = tmp.text();
    let end = src.len() - (buf.text().len() - t.end);
    // Formatted cells start two characters after their opening `|`.
    let line = if row == 0 { 0 } else { row + 1 };
    let line_start = start + src[start..].split('\n').take(line).map(|l| l.len() + 1).sum::<usize>();
    let line_text = &src[line_start..line_start + src[line_start..].find('\n').unwrap_or(src.len() - line_start)];
    let pipe =
        line_text.match_indices('|').filter(|(i, _)| !line_text[..*i].ends_with('\\')).nth(col).map_or(0, |(i, _)| i);
    // Past the `|` and its space; never inside a letter, should the cell
    // not have come out lined up.
    let mut caret = (line_start + pipe + 2).min(line_start + line_text.len());
    while !src.is_char_boundary(caret) {
        caret -= 1;
    }
    let table = src[start..end].to_owned();
    buf.replace_with_selection(start..t.end, &table, Selection::caret(caret), EditKind::Other);
}

/// Adds an empty column beside the caret's (`before` it or after), with
/// the caret in it. False outside a table.
pub fn insert_column(st: &State, before: bool) -> Option<Edit> {
    let mut buf = Scratch::new(st);
    let doc = st.analysis().document();
    let mut t = table_text(&buf, doc)?;
    let at = if before { t.col } else { t.col + 1 };
    for row in &mut t.rows {
        row.resize(t.aligns.len(), String::new());
        // Inside a merged span (`<` joins the cell on its left) the new
        // cell joins it too.
        let inside = at > 0 && row.get(at).is_some_and(|c| c.trim() == "<");
        row.insert(at, if inside { "<".to_owned() } else { String::new() });
    }
    t.aligns.insert(at, Align::Left);
    let row = t.row;
    write_table(&mut buf, &t, row, at);
    Some(buf.edit(st))
}

/// Removes the caret's column, unless it is the only one.
pub fn delete_column(st: &State) -> Option<Edit> {
    let mut buf = Scratch::new(st);
    let doc = st.analysis().document();
    let mut t = table_text(&buf, doc)?;
    if t.aligns.len() < 2 {
        return None;
    }
    for row in &mut t.rows {
        row.resize(t.aligns.len(), String::new());
        let gone = row.remove(t.col);
        // A span started by the removed cell now starts at its next cell.
        if gone.trim() != "<"
            && let Some(next) = row.get_mut(t.col)
            && next.trim() == "<"
        {
            *next = gone;
        }
    }
    t.aligns.remove(t.col);
    let (row, col) = (t.row, t.col.min(t.aligns.len() - 1));
    write_table(&mut buf, &t, row, col);
    Some(buf.edit(st))
}

/// Aligns the caret's column as `align`, or, when it is aligned so
/// already, takes the alignment off. Left is how a column aligns unless
/// told otherwise, so aligning one left takes its alignment off.
pub fn align_column(st: &State, align: Align) -> Option<Edit> {
    let mut buf = Scratch::new(st);
    let doc = st.analysis().document();
    let mut t = table_text(&buf, doc)?;
    let a = &mut t.aligns[t.col];
    *a = if *a == align { Align::Left } else { align };
    let (row, col) = (t.row, t.col);
    write_table(&mut buf, &t, row, col);
    Some(buf.edit(st))
}

/// Adds an empty row above or below the caret's, with the caret in it;
/// nothing goes above the header.
pub fn insert_row(st: &State, above: bool) -> Option<Edit> {
    let mut buf = Scratch::new(st);
    let doc = st.analysis().document();
    let mut t = table_text(&buf, doc)?;
    if above && t.row == 0 {
        return None;
    }
    let at = if above { t.row } else { t.row + 1 };
    t.rows.insert(at, vec![String::new(); t.aligns.len()]);
    let col = t.col;
    write_table(&mut buf, &t, at, col);
    Some(buf.edit(st))
}

/// Removes the caret's body row; the header row stays.
pub fn delete_row(st: &State) -> Option<Edit> {
    let mut buf = Scratch::new(st);
    let doc = st.analysis().document();
    let mut t = table_text(&buf, doc)?;
    if t.row == 0 || t.rows.len() < 2 {
        return None;
    }
    let gone = t.rows.remove(t.row);
    // Cells joining the removed row from below (`^`) take its text.
    if let Some(next) = t.rows.get_mut(t.row) {
        for (cell, text) in next.iter_mut().zip(gone) {
            if cell.trim() == "^" && text.trim() != "^" {
                *cell = text;
            }
        }
    }
    let (row, col) = (t.row.min(t.rows.len() - 1), t.col);
    write_table(&mut buf, &t, row, col);
    Some(buf.edit(st))
}

fn delimiter(align: Align, w: usize) -> String {
    match align {
        Align::Right => format!("{}:", "-".repeat(w - 1)),
        Align::Center => format!(":{}:", "-".repeat(w - 2)),
        Align::Left => "-".repeat(w),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::session::{Session, SessionId};

    /// A session to run operations in, as the editor does.
    struct Ed {
        session: Session,
        state: State,
    }

    impl Ed {
        fn new(text: impl Into<String>) -> Ed {
            let session = Session::new(SessionId(1), text.into());
            Ed { state: session.state(), session }
        }

        fn text(&self) -> &str {
            self.state.text()
        }

        fn selection(&self) -> Selection {
            self.state.selection()
        }

        fn set_selection(&mut self, sel: Selection) {
            self.session.set_selection(sel);
            self.state = self.session.state();
        }

        /// Commits what `f` makes of the current state; whether it made
        /// anything.
        fn op<E: Into<Option<Edit>>>(&mut self, f: impl FnOnce(&State) -> E) -> bool {
            let Some(e) = f(&self.session.state()).into() else { return false };
            self.session.commit(e.change, e.kind).expect("an operation's edit commits");
            self.state = self.session.state();
            true
        }

        fn insert(&mut self, text: &str) {
            self.op(|st| insert(st, text));
        }

        fn delete_backward(&mut self) {
            self.op(delete_backward);
        }

        fn can_undo(&self) -> bool {
            self.session.can_undo()
        }

        fn undo(&mut self) {
            self.session.undo();
            self.state = self.session.state();
        }
    }

    /// Applies `f` to `text` with the caret at `|` (or selection `[..]`).
    fn run<R>(text: &str, f: impl FnOnce(&mut Ed) -> R) -> String {
        // The caret is `‸`, or `|` when the text has no `‸`.
        let mark = if text.contains('‸') { "‸" } else { "|" };
        let (src, sel) = if let Some(c) = text.find(mark) {
            (text.replacen(mark, "", 1), Selection::caret(c))
        } else {
            let s = text.find('[').unwrap();
            let without = text.replacen('[', "", 1);
            let e = without.find(']').unwrap();
            (without.replacen(']', "", 1), Selection::new(s, e))
        };
        let mut buf = Ed::new(src);
        buf.set_selection(sel);
        f(&mut buf);
        show(&buf)
    }

    fn show(buf: &Ed) -> String {
        let s = buf.selection();
        let mut t = buf.text().to_owned();
        if s.is_empty() {
            t.insert(s.head, '|');
        } else {
            let r = s.range();
            t.insert(r.end, ']');
            t.insert(r.start, '[');
        }
        t
    }

    fn enter(t: &str) -> String {
        run(t, |b| b.op(|st| newline(st, false)))
    }

    /// Types each char of `keys` as `type_bracket` or plain typing would.
    fn typed(t: &str, keys: &str) -> String {
        run(t, |b| {
            for k in keys.chars() {
                let k = k.to_string();
                if !b.op(|st| type_bracket(st, &k)) {
                    b.insert(&k);
                }
            }
        })
    }

    #[test]
    fn table_columns_and_rows_are_added_and_removed() {
        let t = "| Tool | Time |\n|------|-----:|\n| Ours | 1.2s |\n| Other | 2.8s |\n: Speed {#tbl-s}";
        let at = |needle: &str| t.replacen(needle, &format!("{needle}‸"), 1);
        assert_eq!(
            run(&at("| Ours"), |b| assert!(b.op(|st| insert_column(st, false)))),
            "| Tool  |     | Time |\n| ----- | --- | ---: |\n| Ours  | |    | 1.2s |\n| Other |     | 2.8s |\n: Speed {#tbl-s}"
        );
        assert_eq!(
            run(&at("| Tim"), |b| assert!(b.op(|st| insert_column(st, true)))),
            "| Tool  | |    | Time |\n| ----- | --- | ---: |\n| Ours  |     | 1.2s |\n| Other |     | 2.8s |\n: Speed {#tbl-s}"
        );
        assert_eq!(
            run(&at("| Tim"), |b| assert!(b.op(|st| align_column(st, Align::Center)))),
            "| Tool  | |Time |\n| ----- | :--: |\n| Ours  | 1.2s |\n| Other | 2.8s |\n: Speed {#tbl-s}"
        );
        assert!(
            run(&at("| Ours"), |b| assert!(b.op(|st| align_column(st, Align::Left))))
                .starts_with("| Tool  | Time |\n| ----- | ---: |")
        );
        assert_eq!(run("not a ‸table", |b| assert!(!b.op(|st| align_column(st, Align::Right)))), "not a |table");
        assert_eq!(
            run(&at("| Ours"), |b| assert!(b.op(delete_column))),
            "| Time |\n| ---: |\n| |1.2s |\n| 2.8s |\n: Speed {#tbl-s}"
        );
        assert_eq!(
            run(&at("| Ours"), |b| assert!(b.op(delete_row))),
            "| Tool  | Time |\n| ----- | ---: |\n| |Other | 2.8s |\n: Speed {#tbl-s}"
        );
        // One undo restores the table.
        let mut buf = Ed::new(at("| Ours").replace('‸', ""));
        buf.set_selection(Selection::caret(t.find("| Ours").unwrap() + 6));
        assert!(buf.op(|st| insert_column(st, false)));
        buf.undo();
        assert_eq!(buf.text(), t);
        assert_eq!(
            run(&at("| Ours"), |b| assert!(b.op(|st| insert_row(st, true)))),
            "| Tool  | Time |\n| ----- | ---: |\n| |      |      |\n| Ours  | 1.2s |\n| Other | 2.8s |\n: Speed {#tbl-s}"
        );
        assert_eq!(
            run(&at("| Tool"), |b| assert!(b.op(|st| insert_row(st, false)))),
            "| Tool  | Time |\n| ----- | ---: |\n| |      |      |\n| Ours  | 1.2s |\n| Other | 2.8s |\n: Speed {#tbl-s}"
        );
        assert_eq!(run(&at("| Tool"), |b| assert!(!b.op(|st| insert_row(st, true)))), at("| Tool").replace('‸', "|"));
        // A table of only a header keeps its `|---|` line (once dropped, the
        // table turning into text).
        assert_eq!(
            run("| a‸ | b |\n|---|---|", |b| assert!(b.op(|st| insert_column(st, false)))),
            "| a   | |    | b   |\n| --- | --- | --- |"
        );
        // Merged cells keep spanning what they spanned.
        let merged = "| a | < | c |\n|---|---|---|\n| 1‸ | 2 | 3 |";
        assert!(run(merged, |b| assert!(b.op(|st| insert_column(st, false)))).starts_with("| a   | <   | <   | c   |"));
        let m = run(&merged.replace("1‸", "1").replacen("| a ", "| a‸ ", 1), |b| assert!(b.op(delete_column)));
        assert!(m.starts_with("| |a   | c   |"), "{m}");
        let down = "| h | i |\n|---|---|\n| x‸ | y |\n| ^ | z |";
        let m = run(down, |b| assert!(b.op(delete_row)));
        assert!(m.ends_with("| |x   | z   |"), "{m}");
        // The header row stays; so does a lone column.
        assert_eq!(run(&at("| Tool"), |b| assert!(!b.op(delete_row))), at("| Tool").replace('‸', "|"));
        let one = "| a‸ |\n|---|\n| 1 |";
        assert_eq!(run(one, |b| assert!(!b.op(delete_column))), one.replace('‸', "|"));
        assert_eq!(run("text‸", |b| assert!(!b.op(|st| insert_column(st, false)))), "text|");
    }

    #[test]
    fn sections_move_past_their_siblings() {
        let doc = "# A\n\na\n\n## A1\n\nx\n\n# B‸\n\nb\n\n# C\n\nc";
        let up = |t: &str| run(t, |b| assert!(b.op(|st| move_section(st, true))));
        let down = |t: &str| run(t, |b| assert!(b.op(|st| move_section(st, false))));
        // A section takes its subsections along, and the caret.
        assert_eq!(up(doc), "# B|\n\nb\n\n# A\n\na\n\n## A1\n\nx\n\n# C\n\nc");
        // The last section gets a blank line to stand apart; the end keeps none.
        assert_eq!(down(doc), "# A\n\na\n\n## A1\n\nx\n\n# C\n\nc\n\n# B|\n\nb");
        assert_eq!(up(&down(doc).replace('|', "‸")), doc.replace('‸', "|"));
        // Not past the parent, nor past the edges.
        let sub = "# A\n\n## A1‸\n\nx\n\n# B\n\nb";
        assert_eq!(run(sub, |b| assert!(!b.op(|st| move_section(st, true)))), sub.replace('‸', "|"));
        assert_eq!(run(sub, |b| assert!(!b.op(|st| move_section(st, false)))), sub.replace('‸', "|"));
        let top = "Intro‸\n\n# A\n\na";
        assert_eq!(run(top, |b| assert!(!b.op(|st| move_section(st, false)))), top.replace('‸', "|"));
        // A heading-like line in code is not a heading.
        let code = "# A\n\n@code()\n# not\n@end(code)\n\n# B‸\n";
        assert_eq!(up(code), "# B|\n\n# A\n\n@code()\n# not\n@end(code)\n");
        // A caret on a blank line the move takes away stays at its section's
        // end, inside the text (once past it, a crash).
        assert_eq!(down("# A\n‸\n# B é"), "# B é\n\n# A|");
        assert_eq!(up("# A\n\n# B é\n‸\n# C"), "# B é\n|\n# A\n\n# C");
    }

    #[test]
    fn sections_are_dropped_where_the_outline_says() {
        let src = "Intro\n\n# A\n\na\n\n## A1\n\nx\n\n# B\n\nb\n\n# C\n\nc\n";
        let at = |h: &str| src.find(h).unwrap();
        let drop = |from: usize, to: usize| {
            let mut buf = Ed::new(src.to_owned());
            let ok = buf.op(|st| move_section_to(st, from, to));
            let mut out = buf.text().to_owned();
            if ok {
                out.insert(buf.selection().head, '|');
            }
            out
        };
        // Up, with its subsection.
        assert_eq!(drop(at("# C"), at("# A")), "Intro\n\n|# C\n\nc\n\n# A\n\na\n\n## A1\n\nx\n\n# B\n\nb\n");
        // Down, to the end.
        assert_eq!(drop(at("# A"), src.len()), "Intro\n\n# B\n\nb\n\n# C\n\nc\n\n|# A\n\na\n\n## A1\n\nx\n");
        // A subsection into another section.
        assert_eq!(drop(at("## A1"), at("# C")), "Intro\n\n# A\n\na\n\n# B\n\nb\n\n|## A1\n\nx\n\n# C\n\nc\n");
        // A document without a final newline keeps it that way.
        let mut buf = Ed::new("# A\n\na\n\n# B\n\nb".to_owned());
        assert!(buf.op(|st| move_section_to(st, 8, 0)));
        assert_eq!(buf.text(), "# B\n\nb\n\n# A\n\na");
        // Into itself, onto itself, or from no heading: nothing.
        for (from, to) in [(at("# A"), at("## A1")), (at("# B"), at("# B")), (at("# B"), at("# C")), (0, at("# C"))] {
            assert_eq!(drop(from, to), src, "{from} -> {to}");
        }
    }

    #[test]
    fn lines_move_up_and_down() {
        let up = |t: &str| run(t, |b| assert!(b.op(|st| move_lines(st, true))));
        let down = |t: &str| run(t, |b| assert!(b.op(|st| move_lines(st, false))));
        assert_eq!(up("- a\n- b‸b\n- c"), "- b|b\n- a\n- c");
        assert_eq!(down("- a‸\n- b\n- c"), "- b\n- a|\n- c");
        assert_eq!(down("| x |\n|‸ 1 |\n| 2 |"), "| x |\n| 2 |\n|| 1 |");
        // A selection moves whole, and stays selected.
        let mut buf = Ed::new("one\ntwo\nthree\nfour".to_owned());
        buf.set_selection(Selection::new(5, 10));
        assert!(buf.op(|st| move_lines(st, false)));
        assert_eq!((buf.text(), buf.selection().range()), ("one\nfour\ntwo\nthree", 10..15));
        // Ending at the next line's start, it keeps ending at a line start,
        // never past the text or inside a letter (once a crash).
        for (text, up, (a, h), moved, sel) in [
            ("one\ntwo\nthree", false, (0, 4), "two\none\nthree", 4..8),
            ("one\n…two", false, (0, 4), "…two\none", 7..10),
            ("one\ntwo\nthree", true, (4, 8), "two\none\nthree", 0..4),
        ] {
            let mut buf = Ed::new(text.to_owned());
            buf.set_selection(Selection::new(a, h));
            assert!(buf.op(|st| move_lines(st, up)));
            assert_eq!((buf.text(), buf.selection().range()), (moved, sel), "{text:?}");
        }
        // Table headers stay put; body rows move among themselves.
        let table = "| h |\n|---|\n| 1 |\n| 2 |";
        assert_eq!(run("| h‸ |\n|---|\n| 1 |", |b| assert!(!b.op(|st| move_lines(st, false)))), "| h| |\n|---|\n| 1 |");
        assert_eq!(run("| h |\n|:-:|\n| 1‸ |", |b| assert!(!b.op(|st| move_lines(st, true)))), "| h |\n|:-:|\n| 1| |");
        assert_eq!(run("| h |\n|-‸--|\n| 1 |", |b| assert!(!b.op(|st| move_lines(st, false)))), "| h |\n|-|--|\n| 1 |");
        assert_eq!(down(&table.replace("| 1 |", "| 1‸ |")), "| h |\n|---|\n| 2 |\n| 1| |");
        // A rule is not a table line.
        assert_eq!(up("a\n---\nb‸"), "a\nb|\n---");
        // Nothing above the first line or below the last.
        assert_eq!(run("a‸\nb", |b| assert!(!b.op(|st| move_lines(st, true)))), "a|\nb");
        assert_eq!(run("a\nb‸", |b| assert!(!b.op(|st| move_lines(st, false)))), "a\nb|");
    }

    #[test]
    fn brackets_pair_and_step_over() {
        assert_eq!(typed("f‸", "(x)"), "f(x)|");
        assert_eq!(typed("- ‸", "[ ] a"), "- [ ] a|");
        assert_eq!(typed("‸", "{red}"), "{red}|");
        assert_eq!(typed("see ‸", "[x](u)"), "see [x](u)|");
        // Before a word, no closer is added.
        assert_eq!(typed("‸word", "("), "(|word");
        // A closer nothing on the line opened is typed.
        assert_eq!(typed("a‸)", ")"), "a)|)");
    }

    #[test]
    fn languages_in_code_openers() {
        let at = |s: &str| {
            let caret = s.find('‸').unwrap();
            let src = s.replace('‸', "");
            code_language_prefix(&rinc::analyze(src.as_str()), caret).map(|r| src[r].to_owned())
        };
        assert_eq!(at("@code(ru‸)").as_deref(), Some("ru"));
        assert_eq!(at("@code(ru‸").as_deref(), Some("ru"));
        assert_eq!(
            at("text

@callout(note)
@code(c‸)
x
@end(code)
@end(callout)")
            .as_deref(),
            Some("c")
        );
        // Only a code block's language, to its end, as typed.
        assert_eq!(at("@code(‸)"), None);
        assert_eq!(at("@code(ru‸st)"), None);
        assert_eq!(at("@code(rust, p‸)"), None);
        assert_eq!(at("@code(\"ru‸\")"), None);
        assert_eq!(at("@chart(ru‸)"), None);
        assert_eq!(at("@code()\n@code(ru‸)\n@end(code)"), None);
        assert_eq!(at("text @code(ru‸)"), None);
        assert_eq!(at("@code( ru‸)").as_deref(), Some("ru"));
        assert_eq!(at("@code(\n  ru‸)\nx\n@end(code)").as_deref(), Some("ru"));
        assert_eq!(at("@code( ‸)"), None);
    }

    #[test]
    fn an_image_paths_string_closes_on_its_line() {
        let at = |s: &str| {
            let caret = s.find('‸').unwrap();
            let src = s.replace('‸', "");
            string_close(&src, caret).map(|q| src[caret..q].to_owned())
        };
        assert_eq!(at("@img(\"ch‸art.png\")").as_deref(), Some("art.png"));
        assert_eq!(at("@img(\"a‸ \\\"b\\\\\")").as_deref(), Some(" \\\"b\\\\"));
        assert_eq!(at("@img(\"ch‸)\nx\""), None, "not on its line");
    }

    #[test]
    fn paths_in_link_destinations_images_and_charts() {
        let at = |s: &str| {
            let caret = s.find('‸').unwrap();
            let src = s.replace('‸', "");
            path_prefix(&rinc::analyze(src.as_str()), caret).map(|(r, kind)| {
                let kind = match kind {
                    PathKind::Document => "",
                    PathKind::Image => " (image)",
                    PathKind::Data => " (data)",
                };
                format!("{}{kind}", &src[r])
            })
        };
        assert_eq!(at("@chart(\"da‸").as_deref(), Some("da (data)"));
        assert_eq!(at("@chart(\"s.csv\", x=\"m‸").as_deref(), None);
        assert_eq!(at("@chart(\"s.csv\", x=\"m\")\n@bar(\"v‸").as_deref(), None);
        assert_eq!(at("See [a](‸)").as_deref(), Some(""));
        assert_eq!(at("See [a](notes/id‸)").as_deref(), Some("notes/id"));
        assert_eq!(at("@img(\"img‸").as_deref(), Some("img (image)"));
        assert_eq!(at("@img(\"‸\")").as_deref(), Some(" (image)"));
        assert_eq!(at("@img(\"a.png\", caption=\"b‸").as_deref(), None);
        // The whole string so far, as a file's name may hold any of it.
        assert_eq!(at("@img(\"my pics/a (1) #2‸").as_deref(), Some("my pics/a (1) #2 (image)"));
        assert_eq!(at("@img(\"say \\\"hi‸").as_deref(), Some("say \\\"hi (image)"));
        assert_eq!(at("@img(\n  \"Shot 10‸").as_deref(), Some("Shot 10 (image)"));
        // In a quote, as in text, it is no image.
        assert_eq!(at("> @img(\"a b‸").as_deref(), None);
        assert_eq!(at("@img(\"a.png\",\n  caption=\"b‸").as_deref(), None);
        assert_eq!(at("@img(\"a.png\") [c](d‸)").as_deref(), Some("d"));
        assert_eq!(at("See [a](#se‸)"), None);
        assert_eq!(at("See (a‸)"), None);
        assert_eq!(at("`[a](b‸)`"), None);
    }

    #[test]
    fn brackets_wrap_a_selection() {
        let mut buf = Ed::new("a word here".to_owned());
        buf.set_selection(Selection::new(2, 6));
        assert!(buf.op(|st| type_bracket(st, "[")));
        assert_eq!((buf.text(), buf.selection().range()), ("a [word] here", 3..7));
        // Markers too: twice makes bold.
        assert!(buf.op(|st| type_bracket(st, "*")) && buf.op(|st| type_bracket(st, "*")));
        assert_eq!((buf.text(), buf.selection().range()), ("a [**word**] here", 5..9));
        // `_` marks nothing in Rin: it is typed over the selection.
        assert!(!buf.op(|st| type_bracket(st, "_")));
        // Not with nothing selected, nor over lines.
        buf.set_selection(Selection::caret(0));
        assert!(!buf.op(|st| type_bracket(st, "=")));
        buf = Ed::new("a\nb".to_owned());
        buf.set_selection(Selection::new(0, 3));
        assert!(!buf.op(|st| type_bracket(st, "`")));
    }

    /// Enter as the editor presses it with pairing on: closing a block
    /// left open, else a new line.
    fn enter_closing(t: &str) -> String {
        run(t, |b| b.op(|st| close_block(st).unwrap_or_else(|| newline(st, false))))
    }

    #[test]
    fn enter_after_an_opener_left_open_adds_its_closer() {
        assert_eq!(enter_closing("@math()‸"), "@math()\n|\n@end(math)");
        assert_eq!(enter_closing("@math() {#eq}‸"), "@math() {#eq}\n|\n@end(math)");
        assert_eq!(
            enter_closing("@callout(note) {#nt-a}‸\n\nAfter."),
            "@callout(note) {#nt-a}\n|\n@end(callout)\n\nAfter."
        );
        assert_eq!(enter_closing("@code(rust)‸"), "@code(rust)\n|\n@end(code)");
        // Before the `)` its `(` added, as after it.
        assert_eq!(enter_closing("@code(rust‸)"), "@code(rust)\n|\n@end(code)");
        assert_eq!(enter_closing("@code(‸)  "), "@code()\n|\n@end(code)");
        assert_eq!(
            enter_closing("@callout(note)\n@code()‸\n@end(callout)"),
            "@callout(note)\n@code()\n|\n@end(code)\n@end(callout)"
        );
        // Spaces ending the line go.
        assert_eq!(enter_closing("@math()‸  "), "@math()\n|\n@end(math)");
        // In a callout, a callout nests in it, and its formula too.
        assert_eq!(
            enter_closing("@callout(theorem)\n@callout(proof)‸\n@end(callout)"),
            "@callout(theorem)\n@callout(proof)\n|\n@end(callout)\n@end(callout)"
        );
        assert_eq!(
            enter_closing("@callout(tip)\n@math()‸\n@end(callout)"),
            "@callout(tip)\n@math()\n|\n@end(math)\n@end(callout)"
        );
        // With lines after it, its closer comes before them.
        assert_eq!(
            enter_closing("@callout(tip)\n@math()‸\nx\n@end(callout)\n\nAfter"),
            "@callout(tip)\n@math()\n|\n@end(math)\nx\n@end(callout)\n\nAfter"
        );
        // Above a callout, it holds that one: it is closed before it.
        assert_eq!(
            enter_closing("@callout(note)‸\n@callout(tip)\nx\n@end(callout)"),
            "@callout(note)\n|\n@end(callout)\n@callout(tip)\nx\n@end(callout)"
        );
        // One undo step.
        let undone = run("@math()‸", |b| {
            b.op(close_block);
            b.undo();
        });
        assert_eq!(undone, "@math()|");
    }

    #[test]
    fn enter_closes_no_block_already_closed_nor_text() {
        let closes = |t: &str| {
            let mut made = false;
            run(t, |b| made = b.op(close_block));
            made
        };
        // Its own closer, after it.
        assert!(!closes("@math()‸\nx\n@end(math)"));
        assert!(!closes("@callout(note)‸\nx\n@end(callout)"));
        assert!(!closes("@code(rust)‸\nx\n@end(code)"));
        // Above a code block, it holds that block's opener, to its closer.
        assert!(!closes("@code(rust)‸\n\n@code(py)\nx\n@end(code)"));
        // Not inside the opener's parentheses but at their end.
        assert!(!closes("@code(ru‸st)"));
        assert!(!closes("@code(rust‸) x"));
        // Not an opener: a callout of an unknown kind or none, math in a line,
        // `$$`, which opens no block, a marker not at the margin, the caret
        // before the line's end, or arguments left open.
        let not_openers = [
            "@callout(nope)‸",
            "@callout()‸",
            "$x$‸",
            "$$‸",
            "Text @math()‸",
            " @math()‸",
            "> @math()‸",
            "- @math()‸",
            "@math(‸",
            "@math‸()",
            "@callout(no‸te)",
        ];
        for t in not_openers {
            assert!(!closes(t), "{t:?}");
        }
        // In code, `@math()` is code.
        assert!(!closes("@code()\n@math()‸"));
        // A chart isn't closed.
        assert!(!closes("@chart(\"a.csv\", x=\"m\")‸"));
        // A block closed with content stays as it is, when another of its
        // kind is left open.
        assert!(!closes("@code(py)‸\nx\n@end(code)\n\n@code()\ny"));
        assert!(!closes("@callout(note)\n@callout(tip)‸\nx\n@end(callout)"));
        // The closer missing is the code block's, not the callout's.
        assert!(!closes("@callout(note)‸\n@code()\ncode\n@end(callout)"));
        // One left open in a callout that closes is no closer missing here.
        assert!(!closes("@math()‸\n\n@end(math)\n\n@callout(note)\n@math()\nx\n@end(callout)"));
        assert!(!closes("@callout(note)‸\n@math()\nx\n@end(callout)"));
        // A selection is replaced as Enter does.
        assert!(!closes("[@math()]"));
    }

    #[test]
    fn backspace_removes_an_empty_pair() {
        let del = |t: &str| {
            run(t, |b| {
                if !b.op(delete_pair) {
                    b.delete_backward();
                }
            })
        };
        assert_eq!(del("f(‸)"), "f|");
        assert_eq!(del("f(x‸)"), "f(|)");
        assert_eq!(del("(‸x"), "|x");
    }

    fn shift_enter(t: &str) -> String {
        run(t, |b| b.op(|st| newline(st, true)))
    }

    #[test]
    fn enter_starts_a_new_paragraph() {
        assert_eq!(enter("hello|"), "hello\n\n|");
        assert_eq!(enter("# Title|"), "# Title\n\n|");
        assert_eq!(enter("a\n\n|"), "a\n\n\n|");
    }

    #[test]
    fn enter_continues_lists() {
        assert_eq!(enter("- a|"), "- a\n- |");
        assert_eq!(enter("1. a|"), "1. a\n2. |");
        assert_eq!(enter("9. a|"), "9. a\n10. |");
        // Not items to rinc, so not continued.
        assert_eq!(enter("* a|"), "* a\n\n|");
        assert_eq!(enter("1) a|"), "1) a\n\n|");
        assert_eq!(enter("- [x] a|"), "- [x] a\n- [ ] |");
        assert_eq!(enter("- ab|cd"), "- ab\n- |cd");
    }

    #[test]
    fn enter_on_empty_item_ends_list() {
        assert_eq!(enter("- a\n- |"), "- a\n|");
        assert_eq!(enter("- a\n- [ ] |"), "- a\n|");
        // Spaces of more than a byte after the marker too.
        assert_eq!(enter("- a\n-\u{a0}|"), "- a\n|");
    }

    #[test]
    fn rules_are_not_list_items() {
        assert_eq!(enter("---|"), "---\n\n|");
    }

    #[test]
    fn deleting_all_of_a_styled_text_takes_its_markers() {
        let w = |src: &str, r: Range<usize>| {
            let r = widen_deletion(rinc::analyze(src).document(), r);
            format!("{}[{}]{}", &src[..r.start], &src[r.clone()], &src[r.end..])
        };
        // All of `three` (as Option+Backspace deletes it): the `**` go too.
        assert_eq!(w("one two **three**", 10..15), "one two [**three**]");
        // Nested, and with the text before.
        assert_eq!(w("one ***two***", 0..10), "[one ***two***]");
        assert_eq!(w("a `code` and $x$ b", 3..7), "a [`code`] and $x$ b");
        assert_eq!(w("a [link](u) b", 3..7), "a [[link](u)] b");
        // Part of the text: the markers stay.
        assert_eq!(w("**three**", 2..4), "**[th]ree**");
        assert_eq!(w("a **b** c", 7..9), "a **b**[ c]");
    }

    #[test]
    fn dragging_text_moves_it() {
        let drop = |src: &str, from: Range<usize>, to: usize, copy: bool| {
            let mut b = Ed::new(src);
            b.op(|st| move_text(st, from, to, copy));
            let sel = b.selection().range();
            format!("{}[{}]{}", &b.text()[..sel.start], &b.text()[sel.clone()], &b.text()[sel.end..])
        };
        // A word to the end: its space comes along.
        assert_eq!(drop("alpha beta gamma delta", 6..10, 22, false), "alpha gamma delta [beta]");
        // Back to the start.
        assert_eq!(drop("alpha beta gamma", 11..16, 0, false), "[gamma] alpha beta");
        // Into a word's middle: spaced from it.
        assert_eq!(drop("alpha beta", 0..5, 8, false), "be [alpha] ta");
        // All of a bold word's text takes its markers.
        assert_eq!(drop("one **two** three", 6..9, 17, false), "one three [**two**]");
        // Copying leaves it in place.
        assert_eq!(drop("alpha beta", 0..5, 10, true), "alpha beta [alpha]");
        // Onto itself: nothing.
        assert_eq!(drop("alpha beta", 0..5, 3, false), "[]alpha beta");
        // Not words: as is.
        assert_eq!(drop("a, b", 1..2, 4, false), "a b[,]");
    }

    #[test]
    fn text_dropped_from_elsewhere_is_spaced_from_words() {
        let drop = |src: &str, to: usize, text: &str| {
            let mut b = Ed::new(src);
            b.op(|st| drop_text(st, to, text));
            let sel = b.selection().range();
            format!("{}[{}]{}", &b.text()[..sel.start], &b.text()[sel.clone()], &b.text()[sel.end..])
        };
        assert_eq!(drop("one three", 9, "outside"), "one three [outside]");
        assert_eq!(drop("one three", 4, "two"), "one [two] three");
        assert_eq!(drop("one ", 4, "two"), "one [two]");
        assert_eq!(drop("a", 1, "\nline\r\n"), "a[\nline\n]");
    }

    #[test]
    fn kill_line_deletes_to_the_end_of_the_line() {
        let k = |t: &str| {
            let mut killed = String::new();
            let text = run(t, |b| {
                b.op(|st| {
                    let (edit, k) = kill_line(st);
                    killed = k;
                    edit
                })
            });
            (text, killed)
        };
        assert_eq!(k("ab‸ **cd** ef\nnext"), ("ab|\nnext".into(), " **cd** ef".into()));
        // At the end of a line: its line break.
        assert_eq!(k("ab‸\nnext"), ("ab|next".into(), "\n".into()));
        assert_eq!(k("ab‸"), ("ab|".into(), String::new()));
        // Taking all of a bold word's text takes its markers.
        assert_eq!(k("ab **‸cd**"), ("ab |".into(), "**cd**".into()));
    }

    #[test]
    fn enter_continues_definitions() {
        assert_eq!(enter("API\n: Interface.|"), "API\n: Interface.\n: |");
        assert_eq!(enter("API\n:   In|ter"), "API\n:   In\n:   |ter");
        // An empty one ends them, for the next term.
        assert_eq!(enter("API\n: a\n: |"), "API\n: a\n|");
        // A paragraph starting with a colon is just that.
        assert_eq!(enter(": not a definition|"), ": not a definition\n\n|");
    }

    #[test]
    fn enter_continues_quotes() {
        assert_eq!(enter("> a|"), "> a\n> |");
        // Quotes don't nest: `> a` is the quote's text.
        assert_eq!(enter("> > a|"), "> > a\n> |");
        assert_eq!(enter("> a\n> |"), "> a\n|");
        // Without a space after `>`: the marker is one byte, not two (once
        // a crash on a bare `>` or on `>é`).
        assert_eq!(enter("\n\n>|"), "\n\n|");
        assert_eq!(enter(">é|"), ">é\n> |");
        assert_eq!(enter(">a|"), ">a\n> |");
        // In a GitHub alert too.
        assert_eq!(enter("> [!NOTE]\n> a|"), "> [!NOTE]\n> a\n> |");
        assert_eq!(enter("> [!NOTE]\n> a\n> |"), "> [!NOTE]\n> a\n|");
    }

    #[test]
    fn enter_in_code_keeps_indentation() {
        assert_eq!(enter("@code()\n    x|\n@end(code)"), "@code()\n    x\n    |\n@end(code)");
        // Before the `)` of a code block's opener, it goes on after it; a
        // chart's arguments may take lines.
        assert_eq!(enter("@code(rust|)\nx\n@end(code)"), "@code(rust)\n|\nx\n@end(code)");
        assert_eq!(
            enter("@chart(\"a.csv\",|)\n@bar(\"v\")\n@end(chart)"),
            "@chart(\"a.csv\",\n\n|)\n@bar(\"v\")\n@end(chart)"
        );
        assert_eq!(enter("@math()\nx|\n@end(math)"), "@math()\nx\n|\n@end(math)");
    }

    #[test]
    fn shift_enter_in_a_table_cell_does_nothing() {
        let soft = |t: &str| run(t, |b| b.op(|st| newline(st, true)));
        assert_eq!(soft("| a | b |\n|---|---|\n| one‸ two | |"), "| a | b |\n|---|---|\n| one| two | |");
    }

    #[test]
    fn enter_in_table_adds_a_row() {
        assert_eq!(enter("| a | b |\n|---|---|\n| 1 | 2 |‸"), "| a | b |\n|---|---|\n| 1 | 2 |\n| | |  |");
        // On the header: below the delimiter row.
        assert_eq!(enter("| a‸ | b |\n|---|---|\n| 1 | 2 |"), "| a | b |\n|---|---|\n| | |  |\n| 1 | 2 |");
        assert_eq!(enter("| a | b |‸\n|---|--:|"), "| a | b |\n|---|--:|\n| | |  |");
        // Mid-row: the row stays whole.
        assert_eq!(
            enter("| a | b |\n|---|---|\n| 1‸ | 2 |\n| 3 | 4 |"),
            "| a | b |\n|---|---|\n| 1 | 2 |\n| | |  |\n| 3 | 4 |"
        );
    }

    /// The row added is as wide as the table, whatever pipes its cells
    /// hold: an escaped one, or one in code.
    #[test]
    fn enter_in_table_adds_a_row_as_wide_as_the_table() {
        assert_eq!(enter("| a | b |\n|---|---|\n| x\\|y | 2 |‸"), "| a | b |\n|---|---|\n| x\\|y | 2 |\n| | |  |");
        assert_eq!(enter("| a | b |\n|---|---|\n| `x|y` | 2 |‸"), "| a | b |\n|---|---|\n| `x|y` | 2 |\n| | |  |");
    }

    /// Only Enter on the header goes past the delimiter row: a body row
    /// of dashes is a row like any other.
    #[test]
    fn enter_in_table_goes_past_only_the_delimiter_row() {
        assert_eq!(enter("| H |\n|---|\n| a‸ |\n| - |\n| b |"), "| H |\n|---|\n| a |\n| | |\n| - |\n| b |");
    }

    #[test]
    fn enter_replaces_selection() {
        assert_eq!(enter("a[bc]d"), "a\n\n|d");
    }

    #[test]
    fn shift_enter_inserts_hard_break() {
        assert_eq!(shift_enter("a|b"), "a\\\n|b");
        // An item holds none.
        assert_eq!(shift_enter("- a|"), "- a|");
        assert_eq!(shift_enter("> a|"), "> a\\\n> |");
    }

    #[test]
    fn enter_in_front_matter_is_plain() {
        assert_eq!(enter("---\ntitle: x|\n---\n"), "---\ntitle: x\n|\n---\n");
    }

    #[test]
    fn tab_nests_no_list_items() {
        assert_eq!(run("- a\n- b|", |b| assert!(!b.op(|st| indent(st, false)))), "- a\n- b|");
        assert_eq!(run("1. a\n2. b|", |b| assert!(!b.op(|st| indent(st, true)))), "1. a\n2. b|");
    }

    #[test]
    fn tab_in_code_inserts_spaces() {
        assert_eq!(
            run("@code()\n|x\n@end(code)", |b| assert!(b.op(|st| indent(st, false)))),
            "@code()\n    |x\n@end(code)"
        );
        // Shift+Tab: a selection ending in the spaces taken off its line stays
        // at that line's start, not back in the line above (once inside its
        // "é", a crash).
        let back = |t: &str| run(t, |b| assert!(b.op(|st| indent(st, true))));
        assert_eq!(back("@code()\n    [aé\n  ] b\n@end(code)"), "@code()\n[aé\n]b\n@end(code)");
        assert_eq!(back("@code()\n    a[é\n      b]\n@end(code)"), "@code()\na[é\n  b]\n@end(code)");
    }

    #[test]
    fn tab_elsewhere_does_nothing() {
        assert_eq!(run("para|", |b| assert!(!b.op(|st| indent(st, false)))), "para|");
    }

    #[test]
    fn toggle_wrap_wraps_and_unwraps() {
        assert_eq!(run("a [b] c", |b| b.op(|st| toggle_wrap(st, "**", "**"))), "a **[b]** c");
        assert_eq!(run("a **[b]** c", |b| b.op(|st| toggle_wrap(st, "**", "**"))), "a [b] c");
        assert_eq!(run("a [**b**] c", |b| b.op(|st| toggle_wrap(st, "**", "**"))), "a [b] c");
        assert_eq!(run("a | c", |b| b.op(|st| toggle_wrap(st, "*", "*"))), "a *|* c");
    }

    #[test]
    fn wrap_is_one_undo_step() {
        let mut buf = Ed::new("ab");
        buf.set_selection(Selection::new(0, 2));
        buf.op(|st| toggle_wrap(st, "**", "**"));
        buf.undo();
        assert_eq!(buf.text(), "ab");
    }

    #[test]
    fn colors_selection() {
        assert_eq!(run("[hot]", |b| b.op(|st| color(st, Color::rgb(255, 0, 0), false))), "{#ff0000}[hot]{/}");
        assert_eq!(run("[hot]", |b| b.op(|st| color(st, Color::rgb(255, 255, 0), true))), "{bg:#ffff00}[hot]{/}");
    }

    #[test]
    fn links() {
        assert_eq!(run("[site]", |b| b.op(link)), "[site](|)");
    }

    #[test]
    fn headings() {
        assert_eq!(run("tit|le", |b| b.op(|st| set_heading(st, 2))), "## tit|le");
        assert_eq!(run("## tit|le", |b| b.op(|st| set_heading(st, 1))), "# tit|le");
        assert_eq!(run("## tit|le", |b| b.op(|st| set_heading(st, 0))), "tit|le");
        assert_eq!(run("a\n#| b", |b| b.op(|st| set_heading(st, 3))), "a\n### |b");
        assert_eq!(run("tit|le", |b| b.op(|st| shift_heading(st, true))), "###### tit|le");
        assert_eq!(run("## tit|le", |b| b.op(|st| shift_heading(st, true))), "# tit|le");
        assert_eq!(run("# tit|le", |b| b.op(|st| shift_heading(st, true))), "# tit|le");
        assert_eq!(run("## tit|le", |b| b.op(|st| shift_heading(st, false))), "### tit|le");
        assert_eq!(run("###### tit|le", |b| b.op(|st| shift_heading(st, false))), "tit|le");
        // A rule after text is a rule, not an underline.
        assert_eq!(run("tit|le\n---", |b| b.op(|st| set_heading(st, 2))), "## tit|le\n---");
        assert_eq!(run("tit|le", |b| b.op(|st| shift_heading(st, false))), "tit|le");
        assert_eq!(run("#hashtag| here", |b| b.op(|st| shift_heading(st, true))), "###### #hashtag| here");
    }

    #[test]
    fn clears_formatting() {
        let clear = |t: &str| run(t, |b| b.op(clear_formatting));
        assert_eq!(clear("a **b‸old** c"), "a b|old c");
        assert_eq!(clear("[**bold** and *it*] ==hi=="), "[bold and it] ==hi==");
        // Nested styles all go; a link and a formula stay.
        assert_eq!(clear("‸x **a *b* ~~c~~** y"), "|x **a *b* ~~c~~** y");
        assert_eq!(
            run("x **a *b* ~~c~~**‸ y", |b| {
                b.set_selection(Selection::new(0, 17));
                b.op(clear_formatting)
            }),
            "[x a b c] y"
        );
        assert_eq!(clear("H~2~O, m^2^, {red}r‸ed{/}"), "H~2~O, m^2^, r|ed");
        assert_eq!(
            run("~~see [the *docs*](u) and $x^2$~~ end‸", |b| {
                b.set_selection(Selection::new(0, 33));
                b.op(clear_formatting)
            }),
            "[see [the docs](u) and $x^2$] end"
        );
        // Code loses its backticks unless its text is markup.
        assert_eq!(clear("run `l‸s` or `*x*`"), "run l|s or `*x*`");
        assert_eq!(clear("`*x*‸`"), "`*x*|`");
        // In a callout's title, code holding half a pair of parentheses too.
        assert_eq!(
            clear("@callout(note)\n@title(`f(x‸)` and `g`)\n@end(callout)"),
            "@callout(note)\n@title(f(x|) and `g`)\n@end(callout)"
        );
        for code in ["a)‸", "‸(a", "a)‸(b"] {
            let kept = format!("@callout(note)\n@title(`{code}`)\n@end(callout)");
            assert_eq!(clear(&kept), kept.replace('‸', "|"));
        }
        assert_eq!(clear("`a‸)` b"), "a|) b");
        // Code in a link's text that holds its `]` stays, so its address does.
        for kept in ["[`f(x)‸](u)`](v)", "@callout(note)\n@title([`f(x)‸](u)`](v))\n@end(callout)"] {
            assert_eq!(clear(kept), kept.replace('‸', "|"));
        }
        // So does code after a `]` that would be a link's address.
        for kept in ["[a]`(u‸)`", "@callout(note)\n@title([a]`(u‸)`)\n@end(callout)"] {
            assert_eq!(clear(kept), kept.replace('‸', "|"));
        }
        assert_eq!(clear("[a] `(u‸)`"), "[a] (u|)");
        assert_eq!(
            clear("@callout(note)\n@title(`f(x)` and `g‸`)\n@end(callout)"),
            "@callout(note)\n@title(`f(x)` and g|)\n@end(callout)"
        );
        assert_eq!(clear("text `f(x‸)`"), "text f(x|)");
        assert_eq!(clear("plain ‸text"), "plain |text");
    }

    #[test]
    fn selects_lines_and_words() {
        let src = "# Title\nsecond line\n\nlast";
        let at = |p: usize| Selection::caret(p);
        assert_eq!(line_range(src, at(3)), 0..7);
        // Again: the next line joins.
        assert_eq!(line_range(src, Selection::new(0, 7)), 0..19);
        assert_eq!(line_range(src, Selection::new(9, 12)), 8..19);
        assert_eq!(line_range(src, at(20)), 20..20);
        assert_eq!(line_range(src, Selection::new(21, 25)), 21..25);
        assert_eq!(word_range(src, 10), Some(8..14));
        assert_eq!(word_range(src, 14), Some(8..14));
        assert_eq!(word_range("a  b", 2), None);
        assert_eq!(word_range("x **naïve_ok** y", 6), Some(4..13));
    }

    #[test]
    fn toggle_task_checks_and_unchecks() {
        let marker = |t: &str| t.find("- [").unwrap()..t.find("] ").unwrap() + 2;
        for (from, to) in [("- [ ] a", "- [x] a"), ("- [x] a", "- [ ] a")] {
            let mut ed = Ed::new(from);
            assert!(ed.op(|st| toggle_task(st, marker(from))));
            assert_eq!(ed.text(), to);
        }
        assert!(toggle_task(&Ed::new("- a").state, 0..2).is_none());
        // Only `[ ]` and `[x]` are task boxes.
        assert!(toggle_task(&Ed::new("- [X] a").state, 0..5).is_none());
    }

    #[test]
    fn toggle_task_keeps_the_selection_and_undoes_in_one_step() {
        let text = "intro\n- [ ] a\n- [ ] b";
        let mut ed = Ed::new(text);
        ed.set_selection(Selection::new(1, 3));
        assert!(ed.op(|st| toggle_task(st, 6..12)));
        assert_eq!(ed.text(), "intro\n- [x] a\n- [ ] b");
        assert_eq!(ed.selection(), Selection::new(1, 3));
        ed.undo();
        assert_eq!(ed.text(), text);
        assert_eq!(ed.selection(), Selection::new(1, 3));
        assert!(!ed.can_undo());
    }

    #[test]
    fn line_markers_toggle() {
        let mark = |t: &str, m| run(t, |b| b.op(|st| toggle_line_marker(st, m)));
        assert_eq!(mark("tit|le", LineMarker::Bullet), "- tit|le");
        assert_eq!(mark("- tit|le", LineMarker::Bullet), "tit|le");
        assert_eq!(mark("[one\ntwo]\nthree", LineMarker::Numbered), "1. [one\n2. two]\nthree");
        // Another list's markers are replaced; indentation is kept.
        assert_eq!(mark("- [a\n  - b]", LineMarker::Task), "- [ ] [a\n  - [ ] b]");
        assert_eq!(mark("1. a|\n2. b", LineMarker::Bullet), "- a|\n2. b");
        assert_eq!(mark("- [x] do|ne", LineMarker::Task), "do|ne");
        assert_eq!(mark("- [ ] to|do", LineMarker::Bullet), "- to|do");
        // Blank lines stay blank in a list and join a quote.
        assert_eq!(mark("[a\n\nb]", LineMarker::Bullet), "- [a\n\n- b]");
        assert_eq!(mark("[a\n\nb]", LineMarker::Quote), "> [a\n>\n> b]");
        assert_eq!(mark("[> a\n>\n> b]", LineMarker::Quote), "[a\n\nb]");
        // Quoting keeps a list; the caret in a marker goes after it.
        assert_eq!(mark("- [a\n- b]", LineMarker::Quote), "> - [a\n> - b]");
        assert_eq!(mark("-| a", LineMarker::Numbered), "1. |a");
        // A selection ending at a line's start leaves that line alone.
        assert_eq!(mark("[a\n]b", LineMarker::Bullet), "- [a\n]b");
        assert_eq!(mark("|\n\nx", LineMarker::Bullet), "|\n\nx");
    }

    #[test]
    fn inserts_blocks_after_the_current_one() {
        let img = |t: &str| run(t, |b| b.op(|st| insert_block(st, "IMG")));
        assert_eq!(img("|"), "IMG|");
        assert_eq!(img("a|b"), "ab\n\nIMG|");
        assert_eq!(img("first\n\nsec|ond\n\nthird"), "first\n\nsecond\n\nIMG|\n\nthird");
        assert_eq!(img("- a|\n- b"), "- a\n- b\n\nIMG|");
        assert_eq!(img("a\nb|\nc"), "a\nb\nc\n\nIMG|");
    }

    #[test]
    fn inserts_blocks_on_a_blank_line() {
        let img = |t: &str| run(t, |b| b.op(|st| insert_block(st, "IMG")));
        assert_eq!(img("para\n\n|"), "para\n\nIMG|");
        assert_eq!(img("para\n|\nnext"), "para\n\nIMG|\n\nnext");
        assert_eq!(img("para\n\n  |\n\nnext"), "para\n\nIMG|\n\nnext");
        assert_eq!(img("---\nt: x\n---\n|"), "---\nt: x\n---\n\nIMG|");
        assert_eq!(img("---\nt: |x\n---\nbody"), "---\nt: x\n---\n\nIMG|\n\nbody");
    }

    #[test]
    fn paste_normalizes_newlines() {
        assert_eq!(run("a|", |b| b.op(|st| paste(st, "x\r\ny"))), "ax\ny|");
    }

    #[test]
    fn tab_walks_table_cells() {
        let tab = |b: &mut Ed| assert!(b.op(|st| indent(st, false)));
        let back = |b: &mut Ed| assert!(b.op(|st| indent(st, true)));
        let t = "| a‸ | bb |\n|---|---|\n| 1 |  |";
        assert_eq!(run(t, tab), "| a | [bb] |\n|---|---|\n| 1 |  |");
        assert_eq!(run("| a | b‸b |\n|---|---|\n| 1 |  |", tab), "| a | bb |\n|---|---|\n| [1] |  |");
        assert_eq!(run("| a | bb |\n|---|---|\n| 1‸ |  |", tab), "| a | bb |\n|---|---|\n| 1 | | |");
        assert_eq!(run("| a | bb |\n|---|---|\n| 1 | b‸ |", back), "| a | bb |\n|---|---|\n| [1] | b |");
        assert_eq!(run("| a‸ | b |\n|---|---|", back), "| a| | b |\n|---|---|");
    }

    #[test]
    fn tab_past_the_last_cell_adds_a_row() {
        let tab = |b: &mut Ed| assert!(b.op(|st| indent(st, false)));
        assert_eq!(
            run("| a | b |\n|---|---|\n| 1 | 2‸ |\n: Cap", tab),
            "| a | b |\n|---|---|\n| 1 | 2 |\n| | |  |\n: Cap"
        );
    }

    #[test]
    fn pasting_a_url_over_text_links_it() {
        let paste_url = |b: &mut Ed| b.op(|st| paste(st, " https://example.com/a?b=1\n"));
        assert_eq!(run("See [the report] now", paste_url), "See [the report](https://example.com/a?b=1)| now");
        assert_eq!(run("Mail [me]", |b| b.op(|st| paste(st, "mailto:a@b.c"))), "Mail [me](mailto:a@b.c)|");
        // No selection, several words or a line break: plain paste.
        assert_eq!(run("Go |", |b| b.op(|st| paste(st, "https://x.io"))), "Go https://x.io|");
        assert_eq!(run("[a]", |b| b.op(|st| paste(st, "see https://x.io"))), "see https://x.io|");
        assert_eq!(run("[a\nb]", |b| b.op(|st| paste(st, "https://x.io"))), "https://x.io|");
        assert_eq!(run("[a]", |b| b.op(|st| paste(st, "https://"))), "https://|");
        // An address holds parentheses in pairs, and `\` escapes in one.
        assert_eq!(run("[a]", |b| b.op(|st| paste(st, "https://x.io/R_(b)"))), "[a](https://x.io/R_(b))|");
        for text in ["https://x.io/R_(b", "https://x.io/)R(", "https://x.io/\\(b)"] {
            assert_eq!(run("[a]", |b| b.op(|st| paste(st, text))), format!("{text}|"));
        }
    }

    #[test]
    fn document_info_adds_or_finds_front_matter() {
        let info = |b: &mut Ed| b.op(|st| document_info(st, "2026-11-27"));
        assert_eq!(run("# Report|", info), "---\ntitle: |\nauthor: \ndate: 2026-11-27\n---\n\n# Report");
        assert_eq!(run("|", info), "---\ntitle: |\nauthor: \ndate: 2026-11-27\n---\n");
        assert_eq!(run("---\ntitle: Plan\n---\n\nText|", info), "---\ntitle: [Plan]\n---\n\nText");
        assert_eq!(run("---\ntoc: true\n---\nText|", info), "---|\ntoc: true\n---\nText");
        // The result is front matter the parser reads.
        let mut buf = Ed::new("Text");
        buf.op(|st| document_info(st, "2026-11-27"));
        let analysis = rinc::analyze(buf.text());
        let doc = analysis.document();
        assert_eq!(doc.front_matter.as_ref().unwrap().get("date"), Some("2026-11-27"));
    }

    #[test]
    fn finds_the_emoji_shortcode_being_typed() {
        let at = |t: &str| {
            let c = t.find('|').unwrap();
            let src = t.replacen('|', "", 1);
            emoji_prefix(&rinc::analyze(src.as_str()), c).map(|r| src[r].to_owned())
        };
        assert_eq!(at("Done :ta|").as_deref(), Some(":ta"));
        assert_eq!(at(":+1|").as_deref(), Some(":+1"));
        assert_eq!(at("(:smile_c|").as_deref(), Some(":smile_c"));
        assert_eq!(at("Done :t|"), None);
        assert_eq!(at("héllo|"), None);
        assert_eq!(at("世界ab|"), None);
        assert_eq!(at("é:ok|"), None);
        assert_eq!(at("— :ok|").as_deref(), Some(":ok"));
        assert_eq!(at("At 10:30|"), None);
        assert_eq!(at("a:bc|"), None);
        assert_eq!(at("Done :tada: |"), None);
        assert_eq!(at("`x :ta|`"), None);
        assert_eq!(at("$x :ta|$"), None);
        assert_eq!(at("$x :ta|"), None, "in a formula left open");
        assert_eq!(at("---\ntitle: x :ta|\n---\nText"), None);
    }

    #[test]
    fn footnotes_take_the_next_number() {
        assert_eq!(run("Claim|.\n", |b| b.op(insert_footnote)), "Claim[^1].\n\n[^1]: |");
        assert_eq!(
            run("A[^1] B|\n\n[^1]: one\n[^note]: x\n", |b| b.op(insert_footnote)),
            "A[^1] B[^2]\n\n[^1]: one\n[^note]: x\n\n[^2]: |"
        );
        assert_eq!(run("[word]", |b| b.op(insert_footnote)), "word[^1]\n\n[^1]: |");
    }

    #[test]
    fn inserted_blocks_can_select_inside() {
        let mut buf = Ed::new("Intro|");
        buf.set_selection(Selection::caret(5));
        buf.op(|st| insert_block_selecting(st, "@math()\nx\n@end(math)", 8..9));
        assert_eq!(show(&buf), "Intro|\n\n@math()\n[x]\n@end(math)");
    }

    fn format(src: &str, caret: usize) -> (bool, String, usize) {
        let mut buf = Ed::new(src);
        buf.set_selection(Selection::caret(caret));
        let ok = buf.op(format_table);
        (ok, buf.text().to_owned(), buf.selection().head)
    }

    #[test]
    fn formats_tables() {
        let src = "Intro\n\n|Tool|Time|Note|\n|-|-:|:-:|\n|Ours|1.2s|fast|\n|Theirs|10s||\n: Speed {#tbl}\n\nAfter";
        let caret = src.find("Theirs").unwrap() + 2;
        let (ok, text, at) = format(src, caret);
        assert!(ok);
        assert_eq!(
            text,
            "Intro\n\n| Tool   | Time | Note |\n| ------ | ---: | :--: |\n| Ours   | 1.2s | fast |\n| Theirs |  10s |      |\n: Speed {#tbl}\n\nAfter"
        );
        assert_eq!(&text[at - 2..at + 4], "Theirs", "the caret stays in its cell");
        // Already formatted: nothing to undo.
        let mut buf = Ed::new(text.clone());
        buf.set_selection(Selection::caret(at));
        assert!(buf.op(format_table));
        assert!(!buf.can_undo());
    }

    #[test]
    fn a_caret_outside_the_cells_stays_off_letters() {
        // On the `|` after "é" the old offset lands inside the "é" that the
        // new spacing moves under it (once a crash). A table of only a header
        // keeps its `|---|` line (once dropped).
        let src = "|aé|b|\n|-|-|\n";
        let (ok, text, at) = format(src, src.find("é|").unwrap() + "é".len());
        assert!(ok);
        assert_eq!(text, "| aé  | b   |\n| --- | --- |\n");
        assert!(text.is_char_boundary(at), "{at}");
    }

    #[test]
    fn keeps_escaped_pipes_and_wide_text() {
        let (ok, text, _) = format("|a|b|\n|-|-|\n|`x|y`|é\\||\n", 0);
        assert!(ok);
        assert_eq!(text, "| a     | b   |\n| ----- | --- |\n| `x|y` | é\\| |\n");
    }

    #[test]
    fn leaves_rows_of_another_width_and_other_blocks_alone() {
        // A row of another width is no row of the table, but text after it.
        let src = "| a | b |\n|---|---|\n| 1 | 2 | 3 |";
        assert_eq!(format(src, 0), (true, "| a   | b   |\n| --- | --- |\n| 1 | 2 | 3 |".to_owned(), 0));
        assert!(!format("text", 0).0);
    }

    #[test]
    fn typing_and_deleting_go_by_whole_characters() {
        let mut b = Ed::new("");
        for c in ["h", "é", "l", "l", "o"] {
            b.insert(c);
        }
        assert_eq!((b.text(), b.selection()), ("héllo", Selection::caret(6)));
        b.set_selection(Selection::new(6, 0));
        b.insert("hi");
        assert_eq!((b.text(), b.selection()), ("hi", Selection::caret(2)), "typing replaces the selection");
        let mut b = Ed::new("aé");
        b.set_selection(Selection::caret(3));
        b.delete_backward();
        assert_eq!((b.text(), b.selection()), ("a", Selection::caret(1)));
        b.delete_backward();
        b.delete_backward();
        assert_eq!(b.text(), "");
        assert!(!b.op(delete_backward), "nothing before the caret");
        let mut b = Ed::new("aéc");
        b.set_selection(Selection::caret(1));
        assert!(b.op(delete_forward));
        assert_eq!((b.text(), b.selection()), ("ac", Selection::caret(1)), "the caret stays");
        b.set_selection(Selection::caret(2));
        assert!(!b.op(delete_forward), "nothing after it");
        // A selection inside a character goes to its start.
        let mut b = Ed::new("é");
        b.set_selection(Selection::caret(1));
        assert_eq!(b.selection(), Selection::caret(0));
        b.set_selection(Selection::caret(9));
        assert_eq!(b.selection(), Selection::caret(2));
    }
}
