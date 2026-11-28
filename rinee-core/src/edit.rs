//! Editing commands: what Enter, Tab and formatting shortcuts do to the
//! source, depending on where the caret is.

use std::ops::Range;

use crate::ast::{Align, Block, BlockKind, Cell, Document, Inline, InlineKind};
use crate::buffer::{Buffer, EditKind, Selection};
use crate::color::Color;

/// Enter (`soft == false`) or Shift+Enter (`soft == true`).
pub fn newline(buf: &mut Buffer, doc: &Document, soft: bool) {
    let sel = buf.selection();
    let caret = sel.range().start;
    let src = buf.text();
    let ls = line_start(src, caret);
    let line = &src[ls..line_end(src, caret)];
    let ctx = context(&doc.blocks, caret);
    let in_front_matter = doc.front_matter.as_ref().is_some_and(|f| f.span.start < caret && caret < f.span.end);

    let indent: String = line.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
    let insert = if in_front_matter || matches!(ctx, Some(Ctx::Code | Ctx::Math)) {
        format!("\n{indent}")
    } else if ctx == Some(Ctx::Table) {
        let trimmed = line.trim();
        // A cell can't hold a newline: Shift+Enter breaks its line with `<br>`.
        if soft && trimmed.starts_with('|') {
            buf.replace(sel.range(), "<br>", EditKind::Other);
            return;
        }
        // Enter anywhere in a row adds a row below it rather than
        // splitting it.
        if !soft && trimmed.starts_with('|') {
            let cols = row_cells(trimmed).max(1);
            let row = format!("\n{indent}|{}", "  |".repeat(cols));
            let mut end = ls + line.trim_end().len();
            // On the header, the row goes below the delimiter row.
            let next_start = line_end(src, caret) + 1;
            if next_start <= src.len() {
                let next_end = line_end(src, next_start);
                let next = src[next_start..next_end].trim();
                if next.contains('-') && next.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')) {
                    end = next_end;
                }
            }
            let caret_at = end + indent.len() + 3;
            buf.replace_with_selection(end..end, &row, Selection::caret(caret_at), EditKind::Other);
            return;
        }
        format!("\n{indent}")
    } else if let Some(item) = list_line(line) {
        if !soft && line[item.content..].trim().is_empty() && caret >= ls + item.content {
            // Enter on an empty item ends the list.
            buf.replace_with_selection(ls..ls + line.len(), "", Selection::caret(ls), EditKind::Other);
            return;
        }
        let pad = " ".repeat(item.content);
        if soft {
            format!("\\\n{pad}")
        } else {
            let marker = item.next_marker();
            format!("\n{}{}", &line[..item.indent], marker)
        }
    } else if let Some((prefix, marker_len)) = quote_prefix(line) {
        if !soft && line[marker_len..].trim().is_empty() {
            buf.replace_with_selection(ls..ls + line.len(), "", Selection::caret(ls), EditKind::Other);
            return;
        }
        if soft { format!("\\\n{prefix}") } else { format!("\n{prefix}") }
    } else if !soft
        && ctx == Some(Ctx::Definition)
        && let Some(prefix) = definition_prefix(line)
    {
        if line[prefix.len()..].trim().is_empty() {
            // Enter on an empty definition ends it, for the next term.
            buf.replace_with_selection(ls..ls + line.len(), "", Selection::caret(ls), EditKind::Other);
            return;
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
}

/// Tab (`outdent == false`) or Shift+Tab. Returns false if Tab has no
/// meaning here, so the caller can leave the key alone.
pub fn indent(buf: &mut Buffer, doc: &Document, outdent: bool) -> bool {
    if table_tab(buf, doc, outdent) {
        return true;
    }
    let sel = buf.selection();
    let range = sel.range();
    let src = buf.text().to_owned();
    let ctx = context(&doc.blocks, range.start);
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

    let is_list = lines.iter().any(|(_, l)| list_line(l).is_some());
    let width = if is_list {
        lines.iter().find_map(|(_, l)| list_line(l)).map_or(2, |m| m.content - m.indent)
    } else if ctx == Some(Ctx::Code) {
        4
    } else {
        return false;
    };

    if !is_list && !outdent && sel.is_empty() {
        buf.insert(&" ".repeat(width));
        return true;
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
        return true;
    }
    // An end keeps its column in its own line, less the spaces taken off
    // it, never before the line's start (nor in the line above).
    let shift = |p: usize| {
        let &(pos, new_pos, d) = moves.iter().rfind(|m| m.0 <= p).unwrap_or(&moves[0]);
        new_pos + ((p - pos) as isize + d).max(0) as usize
    };
    let new_sel = Selection::new(shift(sel.anchor), shift(sel.head));
    buf.replace_with_selection(first..last_end, &out, new_sel, EditKind::Other);
    true
}

/// Wraps the selection in `open`/`close`, or unwraps it if already wrapped.
pub fn toggle_wrap(buf: &mut Buffer, open: &str, close: &str) {
    let sel = buf.selection();
    let r = sel.range();
    let src = buf.text();
    let before = r.start.checked_sub(open.len()).filter(|&s| src.is_char_boundary(s) && &src[s..r.start] == open);
    let after = src.get(r.end..r.end + close.len()).filter(|t| *t == close);
    if let (Some(s), Some(_)) = (before, after) {
        let inner = src[r.clone()].to_owned();
        let new_sel = Selection::new(s, s + inner.len());
        buf.replace_with_selection(s..r.end + close.len(), &inner, new_sel, EditKind::Other);
        return;
    }
    let text = &src[r.clone()];
    if text.len() >= open.len() + close.len() && text.starts_with(open) && text.ends_with(close) && !text.is_empty() {
        let inner = text[open.len()..text.len() - close.len()].to_owned();
        let new_sel = Selection::new(r.start, r.start + inner.len());
        buf.replace_with_selection(r, &inner, new_sel, EditKind::Other);
        return;
    }
    let wrapped = format!("{open}{text}{close}");
    let new_sel = Selection::new(r.start + open.len(), r.end + open.len());
    buf.replace_with_selection(r, &wrapped, new_sel, EditKind::Other);
}

/// Colors the selection (text color, or background when `background`).
pub fn color(buf: &mut Buffer, color: Color, background: bool) {
    let tag = if background { format!("{{bg:{}}}", color.to_hex()) } else { format!("{{{}}}", color.to_hex()) };
    toggle_wrap(buf, &tag, "{/}");
}

/// Wraps the selection in a link, putting the caret where the URL goes.
pub fn link(buf: &mut Buffer) {
    let r = buf.selection().range();
    let text = buf.text()[r.clone()].to_owned();
    let replacement = format!("[{text}]()");
    let caret = r.start + text.len() + 3;
    buf.replace_with_selection(r, &replacement, Selection::caret(caret), EditKind::Other);
}

/// `<h1 …>…</h1>` to `<h6>` filling `line`: its level, and where its
/// text starts and ends.
fn html_heading(line: &str) -> Option<(u8, usize, usize)> {
    let b = line.as_bytes();
    if b.len() < 4 || b[0] != b'<' || !b[1].eq_ignore_ascii_case(&b'h') || !(b'1'..=b'6').contains(&b[2]) {
        return None;
    }
    if !(b[3] == b'>' || b[3].is_ascii_whitespace()) {
        return None;
    }
    let level = b[2] - b'0';
    let open = line.find('>')? + 1;
    let t = line.trim_end();
    let close = format!("</h{level}>");
    let ends =
        t.len() >= open + close.len() && t.as_bytes()[t.len() - close.len()..].eq_ignore_ascii_case(close.as_bytes());
    ends.then_some((level, open, t.len() - close.len()))
}

/// Makes the caret's line a heading of `level` (0 for a paragraph).
pub fn set_heading(buf: &mut Buffer, level: u8) {
    let sel = buf.selection();
    let src = buf.text();
    let ls = line_start(src, sel.head);
    let line = &src[ls..line_end(src, sel.head)];
    if let Some((_, open, close)) = html_heading(line) {
        // Its tags renamed, their attributes kept; an aligned one made a
        // paragraph stays aligned.
        let attrs = &line[3..open - 1];
        let (new_open, new_close) = match level.min(6) {
            0 if attrs.trim().is_empty() => (String::new(), String::new()),
            0 => (format!("<p{attrs}>"), "</p>".to_owned()),
            n => (format!("<h{n}{attrs}>"), format!("</h{n}>")),
        };
        let text = &line[open..close];
        let end = line.trim_end().len();
        let replacement = format!("{new_open}{text}{new_close}");
        let shift = |p: usize| ls + new_open.len() + (p - ls).clamp(open, close) - open;
        let new_sel = Selection::new(shift(sel.anchor.max(ls)), shift(sel.head));
        buf.replace_with_selection(ls..ls + end, &replacement, new_sel, EditKind::Other);
        return;
    }
    if let Some((span, _)) = setext_heading_at(src, sel.head) {
        // Underlined: its text, on one line, gets the `#`s instead.
        let under = span.start + src[span.clone()].rfind('\n').unwrap_or(0);
        // Later lines lose the quote or list indentation the underline has.
        let underline = &src[under + 1..span.end];
        let inset = &underline[..underline.find(['=', '-']).unwrap_or(0)];
        let text = src[span.start..under]
            .lines()
            .enumerate()
            .map(
                |(i, l)| {
                    if i == 0 { l } else { l.strip_prefix(inset).or(l.strip_prefix(inset.trim_end())).unwrap_or(l) }
                },
            )
            .map(str::trim)
            .collect::<Vec<_>>()
            .join(" ");
        let prefix = if level == 0 { String::new() } else { format!("{} ", "#".repeat(level.min(6) as usize)) };
        let first_line = src[span.start..].find('\n').map_or(span.end, |n| span.start + n);
        // From the text's start, past the line's indentation.
        let lead = src[span.start..first_line].len() - src[span.start..first_line].trim_start().len();
        let at = if sel.head <= first_line { sel.head.saturating_sub(span.start + lead) } else { text.len() };
        let caret = span.start + prefix.len() + at.min(text.len());
        buf.replace_with_selection(span, &format!("{prefix}{text}"), Selection::caret(caret), EditKind::Other);
        return;
    }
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
}

/// The setext heading (text underlined with `===` or `---`) holding
/// `caret`, if any: its span, underline included, and level.
fn setext_heading_at(src: &str, caret: usize) -> Option<(Range<usize>, u8)> {
    fn find(blocks: &[Block], src: &str, caret: usize) -> Option<(Range<usize>, u8)> {
        blocks.iter().filter(|b| b.span.start <= caret && caret <= b.span.end).find_map(|b| match &b.kind {
            BlockKind::Heading { level, .. }
                if src[b.span.clone()].contains('\n') && !src[b.span.clone()].starts_with(['#', '<']) =>
            {
                Some((b.span.clone(), *level))
            }
            BlockKind::Quote(bs)
            | BlockKind::FootnoteDef { blocks: bs, .. }
            | BlockKind::Aligned { blocks: bs, .. }
            | BlockKind::Container { blocks: bs, .. } => find(bs, src, caret),
            BlockKind::List(l) => l.items.iter().find_map(|it| find(&it.blocks, src, caret)),
            _ => None,
        })
    }
    find(&crate::parse(src).blocks, src, caret)
}

/// Raises (`up`) or lowers the caret line one step on the ladder
/// paragraph, Heading 6, …, Heading 1: Paragraph › Increase and Decrease
/// Heading Level. Heading 1 can't go higher, nor a paragraph lower.
pub fn shift_heading(buf: &mut Buffer, up: bool) {
    let src = buf.text();
    let caret = buf.selection().head;
    let line = &src[line_start(src, caret)..line_end(src, caret)];
    let hashes = line.bytes().take_while(|&c| c == b'#').count();
    let level = if let Some((_, level)) = setext_heading_at(src, caret) {
        level
    } else if (1..=6).contains(&hashes) && (line.len() == hashes || line[hashes..].starts_with(' ')) {
        hashes as u8
    } else {
        html_heading(line).map_or(0, |(level, ..)| level)
    };
    let to = match (level, up) {
        (1, true) | (0, false) => return,
        (0, true) => 6,
        (6, false) => 0,
        (n, true) => n - 1,
        (n, false) => n + 1,
    };
    set_heading(buf, to);
}

/// Takes the markers off every styled text and code span the selection
/// touches (or the caret is inside), keeping links, formulas and the like.
/// Code whose text would turn into markup without its backticks stays.
pub fn clear_formatting(buf: &mut Buffer, doc: &Document) {
    fn visit(inlines: &[Inline], r: &Range<usize>, cuts: &mut Vec<Range<usize>>) {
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
                    if !code.contains(['*', '_', '~', '^', '=', '[', '{', '\\', '$', '<', '@', '#', '`']) {
                        cuts.push(i.span.start..content.start);
                        cuts.push(content.end..i.span.end);
                    }
                }
                InlineKind::Emph(c)
                | InlineKind::Strong(c)
                | InlineKind::Strike(c)
                | InlineKind::Highlight(c)
                | InlineKind::Underline(c)
                | InlineKind::Kbd(c)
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
                    visit(c, r, cuts);
                }
                InlineKind::Link { children, .. } => visit(children, r, cuts),
                InlineKind::Note { content, .. } => visit(content, r, cuts),
                _ => {}
            }
        }
    }
    let sel = buf.selection();
    let r = sel.range();
    let mut cuts = Vec::new();
    each_inlines(&doc.blocks, &mut |inlines| visit(inlines, &r, &mut cuts));
    cuts.retain(|c| !c.is_empty());
    if cuts.is_empty() {
        return;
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
pub fn toggle_line_marker(buf: &mut Buffer, marker: LineMarker) {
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
        return;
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
    let mut out = String::new();
    let mut prev = start;
    for (ls, old, new) in &lines {
        out.push_str(&src[prev..*ls]);
        out.push_str(new);
        prev = ls + old;
    }
    out.push_str(&src[prev..end]);
    // Positions move with their line's prefix; one inside an old prefix
    // goes to the end of the new one.
    let map = |p: usize| {
        let mut delta = 0isize;
        for (ls, old, new) in &lines {
            if p < *ls {
                break;
            }
            if p < ls + old {
                return (*ls as isize + delta) as usize + new.len();
            }
            delta += new.len() as isize - *old as isize;
        }
        (p as isize + delta) as usize
    };
    let new_sel = Selection::new(map(sel.anchor), map(sel.head));
    buf.replace_with_selection(start..end, &out, new_sel, EditKind::Other);
}

/// Inserts text at the caret as one undo step, normalizing line endings.
/// A URL pasted over selected text links that text instead.
/// Moves the lines the selection touches above the line before them (`up`)
/// or below the line after, keeping them selected. False at the edge.
pub fn move_lines(buf: &mut Buffer, up: bool) -> bool {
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
            return false;
        }
        let above = src[..start - 1].rfind('\n').map_or(0, |i| i + 1);
        let prev = &src[above..start - 1];
        (above..end, format!("{lines}\n{prev}"), -((start - above) as isize), prev)
    } else {
        if end == src.len() {
            return false;
        }
        let below = src[end + 1..].find('\n').map_or(src.len(), |i| end + 1 + i);
        let next = &src[end + 1..below];
        (start..below, format!("{next}\n{lines}"), (below - end) as isize, next)
    };
    // A table's header stays above its `|---|` line.
    if is_delimiter_row(other) || lines.lines().any(is_delimiter_row) {
        return false;
    }
    // A selection ending at the next line's start keeps ending at the start
    // of the line after the moved ones (that line itself doesn't move).
    let len = src.len();
    let shifted = |p: usize| p.saturating_add_signed(shift);
    let moved = |p: usize| if p <= end { shifted(p) } else { (shifted(end) + 1).min(len) };
    let after = Selection::new(moved(sel.anchor), moved(sel.head));
    buf.replace_with_selection(range, &text, after, EditKind::Other);
    true
}

/// Moves the section holding the caret (its heading and all up to the
/// next heading of its level or above) before the previous section of its
/// level (`up`) or after the next, never out of its parent. The caret moves
/// with it. False when there is no such section.
pub fn move_section(buf: &mut Buffer, doc: &Document, up: bool) -> bool {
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
    let Some(i) = heads.iter().rposition(|&(at, _)| at <= caret) else { return false };
    let level = heads[i].1;
    // Where the section starting at heading `j` ends.
    let end = |j: usize| heads[j + 1..].iter().find(|h| h.1 <= heads[j].1).map_or(src.len(), |h| h.0);
    let (first, second) = if up {
        let Some(p) = heads[..i].iter().rposition(|h| h.1 <= level) else { return false };
        if heads[p].1 != level {
            return false;
        }
        (p, i)
    } else {
        let e = end(i);
        let Some(n) = heads.iter().position(|h| h.0 == e) else { return false };
        if heads[n].1 != level {
            return false;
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
    true
}

/// Moves the section whose heading starts at `from` (with its subsections)
/// to just before the heading starting at `to`, or to the end when `to` is
/// the text's length: an outline dragged into a new order. The caret goes
/// to the moved heading. False when `from` is no heading or `to` lies in
/// the section itself.
pub fn move_section_to(buf: &mut Buffer, doc: &Document, from: usize, to: usize) -> bool {
    let src = buf.text();
    let heads: Vec<(usize, u8)> = doc
        .blocks
        .iter()
        .filter_map(|b| match &b.kind {
            BlockKind::Heading { level, .. } => Some((b.span.start, *level)),
            _ => None,
        })
        .collect();
    let Some(i) = heads.iter().position(|h| h.0 == from) else { return false };
    let end = heads[i + 1..].iter().find(|h| h.1 <= heads[i].1).map_or(src.len(), |h| h.0);
    if (from..=end).contains(&to) || !(to == src.len() || heads.iter().any(|h| h.0 == to)) {
        return false;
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
    true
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

/// Brackets typed in pairs.
const PAIRS: [(char, char); 3] = [('(', ')'), ('[', ']'), ('{', '}')];

/// Markers that wrap a one-line selection typed over it: twice for bold,
/// strike or highlight.
const MARKS: [char; 6] = ['*', '_', '`', '~', '=', '$'];

/// Types a bracket the way editors pair them: an opener, or a Markdown
/// marker, over a one-line selection wraps it; an opener before whitespace, a closer or the end
/// adds its closer; a closer just before the same closer, left open on its
/// line, steps over it. False when `text` is not handled here.
pub fn type_bracket(buf: &mut Buffer, text: &str) -> bool {
    let mut chars = text.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else { return false };
    let sel = buf.selection().range();
    let src = buf.text();
    let after = src[sel.end..].chars().next();
    if MARKS.contains(&c) && !sel.is_empty() && !src[sel.clone()].contains('\n') {
        let wrapped = format!("{c}{}{c}", &src[sel.clone()]);
        let inside = Selection::new(sel.start + 1, sel.end + 1);
        buf.replace_with_selection(sel, &wrapped, inside, EditKind::Other);
        return true;
    }
    if let Some(&(open, close)) = PAIRS.iter().find(|p| p.0 == c) {
        if !sel.is_empty() {
            let inner = &src[sel.clone()];
            if inner.contains('\n') {
                return false;
            }
            let wrapped = format!("{open}{inner}{close}");
            let inside = Selection::new(sel.start + 1, sel.end + 1);
            buf.replace_with_selection(sel, &wrapped, inside, EditKind::Other);
            return true;
        }
        if after.is_none_or(|a| a.is_whitespace() || PAIRS.iter().any(|p| p.1 == a)) {
            let caret = Selection::caret(sel.start + 1);
            buf.replace_with_selection(sel, &format!("{open}{close}"), caret, EditKind::Typing);
            return true;
        }
        return false;
    }
    let Some(&(open, close)) = PAIRS.iter().find(|p| p.1 == c) else { return false };
    if !sel.is_empty() || after != Some(close) {
        return false;
    }
    let line = &src[src[..sel.start].rfind('\n').map_or(0, |i| i + 1)..sel.start];
    if line.matches(open).count() <= line.matches(close).count() {
        return false;
    }
    buf.set_selection(Selection::caret(sel.start + 1));
    true
}

/// Backspace between an empty pair of brackets removes both. False when
/// the caret is not there.
pub fn delete_pair(buf: &mut Buffer) -> bool {
    let sel = buf.selection();
    if !sel.is_empty() {
        return false;
    }
    let (src, at) = (buf.text(), sel.head);
    let before = src[..at].chars().next_back();
    let after = src[at..].chars().next();
    if !PAIRS.iter().any(|&(o, c)| before == Some(o) && after == Some(c)) {
        return false;
    }
    buf.replace(at - 1..at + 1, "", EditKind::Deleting);
    true
}

pub fn paste(buf: &mut Buffer, text: &str) {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let r = buf.selection().range();
    let selected = &buf.text()[r.clone()];
    if !selected.is_empty() && !selected.contains('\n') && is_url(text.trim()) {
        let link = format!("[{selected}]({})", text.trim());
        let caret = r.start + link.len();
        buf.replace_with_selection(r, &link, Selection::caret(caret), EditKind::Other);
        return;
    }
    buf.replace(r, &text, EditKind::Other);
}

/// Whether formatted text pasted at `caret` should become Markdown: not in
/// code or math, where it is literal, nor in a table, whose rows are lines.
pub fn takes_formatting(doc: &Document, caret: usize) -> bool {
    !matches!(context(&doc.blocks, caret), Some(Ctx::Code | Ctx::Math | Ctx::Table))
}

/// A single web or mail address.
fn is_url(s: &str) -> bool {
    let rest = ["https://", "http://", "mailto:"].iter().find_map(|p| s.strip_prefix(p));
    rest.is_some_and(|r| !r.is_empty() && !r.contains(char::is_whitespace) && !r.contains(['(', ')', '<', '>']))
}

/// Inserts `text` as a block of its own: on the caret's line when that line
/// is blank, otherwise after the top-level block holding the caret, with
/// blank lines around it as needed. The caret ends after it.
pub fn insert_block(buf: &mut Buffer, doc: &Document, text: &str) {
    insert_block_selecting(buf, doc, text, text.len()..text.len());
}

/// Like `insert_block`, but selects `sel` (offsets within `text`) after.
pub fn insert_block_selecting(buf: &mut Buffer, doc: &Document, text: &str, sel: Range<usize>) {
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
            BlockKind::Table(t) if !t.html => Some(Ctx::Table),
            BlockKind::Quote(inner) => context(inner, caret).or(Some(Ctx::Continuation)),
            BlockKind::Aligned { blocks, .. } => context(blocks, caret),
            // Lines go on with `> ` in an alert.
            BlockKind::Container { blocks, fence: crate::ast::Fence::Alert, .. } => {
                context(blocks, caret).or(Some(Ctx::Continuation))
            }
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

fn row_cells(row: &str) -> usize {
    let inner = row.trim().trim_start_matches('|').trim_end_matches('|');
    inner.split('|').count()
}

struct ListLine<'a> {
    /// Byte length of the indentation.
    indent: usize,
    /// Byte offset of the item content (after marker and task box).
    content: usize,
    marker: &'a str,
    task: bool,
}

impl ListLine<'_> {
    fn next_marker(&self) -> String {
        let task = if self.task { "[ ] " } else { "" };
        let m = self.marker;
        if let Some(num) = m.strip_suffix(['.', ')']) {
            let delim = &m[num.len()..];
            let n: u64 = num.parse().unwrap_or(1);
            format!("{}{delim} {task}", n + 1)
        } else {
            format!("{m} {task}")
        }
    }
}

fn list_line(line: &str) -> Option<ListLine<'_>> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    let rest = &line[indent..];
    let marker_len = if rest.starts_with(['-', '*', '+']) {
        1
    } else {
        let digits = rest.bytes().take_while(|c| c.is_ascii_digit()).count();
        if digits == 0 || digits > 9 || !rest[digits..].starts_with(['.', ')']) {
            return None;
        }
        digits + 1
    };
    let after = &rest[marker_len..];
    if !(after.is_empty() || after.starts_with(' ')) {
        return None;
    }
    let marker = &rest[..marker_len];
    // `---` or `***` is a rule, not an item.
    if marker_len == 1 && after.trim().chars().all(|c| c == marker.chars().next().unwrap()) && after.trim().len() >= 2 {
        return None;
    }
    let mut content = indent + marker_len + after.len().min(1);
    let mut task = false;
    for pat in ["[ ] ", "[x] ", "[X] "] {
        if line[content..].starts_with(pat) {
            content += pat.len();
            task = true;
            break;
        }
    }
    Some(ListLine { indent, content, marker, task })
}

/// The quote markers starting `line`, as the next line repeats them (a
/// space after the last `>` even when the line has none), and their length
/// in `line`.
fn quote_prefix(line: &str) -> Option<(String, usize)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if !line[indent..].starts_with('>') {
        return None;
    }
    let mut end = indent;
    let b = line.as_bytes();
    while end < b.len() && (b[end] == b'>' || b[end] == b' ') {
        end += 1;
    }
    let mut prefix = line[..end].to_owned();
    if !prefix.ends_with(' ') {
        prefix.push(' ');
    }
    Some((prefix, end))
}

/// Tab in a table: selects the next cell's text (the previous one with
/// `back`); past the last cell, adds a row. False outside tables.
fn table_tab(buf: &mut Buffer, doc: &Document, back: bool) -> bool {
    let caret = buf.selection().head;
    let Some(t) = doc.blocks.iter().find_map(|b| match &b.kind {
        BlockKind::Table(t) if !t.html && b.span.start <= caret && caret <= b.span.end => Some(t),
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
pub fn document_info(buf: &mut Buffer, doc: &Document, date: &str) {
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
        return;
    }
    let head = format!("---\ntitle: \nauthor: \ndate: {date}\n---\n");
    let gap = if src.is_empty() || src.starts_with('\n') { "" } else { "\n" };
    let caret = "---\ntitle: ".len();
    buf.replace_with_selection(0..0, &format!("{head}{gap}"), Selection::caret(caret), EditKind::Other);
}

/// The label being typed after an `@` that ends at `caret` (empty right
/// after the `@`), outside code and math: where completing a reference
/// would put the label.
pub fn reference_prefix(src: &str, doc: &Document, caret: usize) -> Option<Range<usize>> {
    if matches!(context(&doc.blocks, caret), Some(Ctx::Code | Ctx::Math)) {
        return None;
    }
    let b = src.as_bytes();
    let start = caret - b[..caret].iter().rev().take_while(|&&c| crate::inline::is_label_byte(c)).count();
    let at = start.checked_sub(1)?;
    if b[at] != b'@' {
        return None;
    }
    // Like the parser: not after a word (mail addresses), and a label
    // starts with a letter or digit.
    let before = src[..at].chars().next_back();
    let first_ok = b.get(start).is_none_or(|c| c.is_ascii_alphanumeric()) || start == caret;
    (before.is_none_or(|c| !c.is_alphanumeric() && c != '_') && first_ok).then_some(start..caret)
}

/// The `:shortcode` being typed that ends at `caret`, colon included, at
/// least two characters after the colon: where completing an emoji would
/// go. Not in code, math or the front matter, nor after a letter or digit
/// (`10:30`, `a:b`).
pub fn emoji_prefix(src: &str, doc: &Document, caret: usize) -> Option<Range<usize>> {
    if in_literal(doc, caret) {
        return None;
    }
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

/// A formula in the source: all of it (with its `$`s), and the math.
struct Formula {
    whole: Range<usize>,
    body: Range<usize>,
    block: bool,
}

fn formulas(src: &str, blocks: &[Block], out: &mut Vec<Formula>) {
    fn inlines(inl: &[Inline], out: &mut Vec<Formula>) {
        for i in inl {
            match &i.kind {
                InlineKind::Math { content, .. } => {
                    out.push(Formula { whole: i.span.clone(), body: content.clone(), block: false });
                }
                _ => inlines(i.children(), out),
            }
        }
    }
    for b in blocks {
        match &b.kind {
            BlockKind::Paragraph(i) | BlockKind::Heading { content: i, .. } => inlines(i, out),
            BlockKind::MathBlock { math, .. } => {
                let text = &src[b.span.clone()];
                if let (Some(open), Some(close)) = (text.find("$$"), text.rfind("$$"))
                    && close > open + 1
                {
                    let body = b.span.start + open + 2..b.span.start + close;
                    // Lines inside a quote carry its `>`: leave those be.
                    if src[body.clone()].trim() == math.trim() {
                        out.push(Formula { whole: b.span.clone(), body, block: true });
                    }
                }
            }
            BlockKind::Quote(bs)
            | BlockKind::FootnoteDef { blocks: bs, .. }
            | BlockKind::Aligned { blocks: bs, .. } => formulas(src, bs, out),
            BlockKind::Container { title, blocks: bs, .. } => {
                inlines(title, out);
                formulas(src, bs, out);
            }
            BlockKind::List(l) => l.items.iter().for_each(|it| formulas(src, &it.blocks, out)),
            BlockKind::DefList(items) => {
                items.iter().flat_map(crate::ast::DefItem::parts).for_each(|bs| formulas(src, bs, out))
            }
            BlockKind::Table(t) => {
                t.header.iter().chain(t.rows.iter().flatten()).for_each(|c| inlines(&c.content, out));
                if let Some(c) = &t.caption {
                    inlines(c, out);
                }
            }
            _ => {}
        }
    }
}

/// Each run of inlines in `blocks`: paragraphs, headings, titles, cells.
pub(crate) fn each_inlines<'a>(blocks: &'a [Block], f: &mut dyn FnMut(&'a [Inline])) {
    for b in blocks {
        match &b.kind {
            BlockKind::Paragraph(i) | BlockKind::Heading { content: i, .. } => f(i),
            BlockKind::Quote(bs)
            | BlockKind::FootnoteDef { blocks: bs, .. }
            | BlockKind::Aligned { blocks: bs, .. } => each_inlines(bs, f),
            BlockKind::Container { title, blocks: bs, .. } => {
                f(title);
                each_inlines(bs, f);
            }
            BlockKind::List(l) => l.items.iter().for_each(|it| each_inlines(&it.blocks, f)),
            BlockKind::DefList(items) => {
                items.iter().flat_map(crate::ast::DefItem::parts).for_each(|bs| each_inlines(bs, f))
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
            | InlineKind::Underline(c)
            | InlineKind::Kbd(c)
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
pub fn move_text(buf: &mut Buffer, doc: &Document, from: Range<usize>, to: usize, copy: bool) {
    let from = widen_deletion(doc, from);
    let src = buf.text();
    if from.is_empty() || (!copy && from.start <= to && to <= from.end) {
        return;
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
}

/// Text dropped from elsewhere at `to`, spaced from the words it lands
/// against when it is words itself, and selected.
pub fn drop_text(buf: &mut Buffer, to: usize, text: &str) {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let (put, lead, trail) = spaced(buf.text(), to, &text);
    let start = to + lead;
    buf.replace_with_selection(to..to, &put, Selection::new(start, start + put.len() - lead - trail), EditKind::Other);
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
pub fn kill_line(buf: &mut Buffer, doc: &Document) -> String {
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
    killed
}

/// Rewrites formulas written in LaTeX as Typst math: those the selection
/// touches, else the one at the caret, else all. One undo step. Returns how
/// many were converted and the commands that kept others from being.
pub fn convert_latex_math(buf: &mut Buffer, doc: &Document) -> (usize, Vec<String>) {
    let src = buf.text();
    let mut all = Vec::new();
    formulas(src, &doc.blocks, &mut all);
    all.retain(|f| crate::latex::looks_like_latex(&src[f.body.clone()]));
    all.sort_by_key(|f| f.body.start);
    let sel = buf.selection().range();
    let touched = |f: &Formula| {
        if sel.is_empty() {
            f.whole.start <= sel.start && sel.start <= f.whole.end
        } else {
            f.whole.start < sel.end && sel.start < f.whole.end
        }
    };
    let chosen: Vec<&Formula> = if all.iter().any(touched) {
        all.iter().filter(|f| touched(f)).collect()
    } else if sel.is_empty() {
        all.iter().collect()
    } else {
        Vec::new()
    };
    let mut unknown: Vec<String> = Vec::new();
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    for f in chosen {
        let latex = &src[f.body.clone()];
        match crate::latex::to_typst(latex) {
            Ok(typst) if !f.block => edits.push((f.body.clone(), typst)),
            Ok(typst) if latex.contains('\n') => edits.push((f.body.clone(), format!("\n{typst}\n"))),
            Ok(typst) => edits.push((f.body.clone(), format!(" {typst} "))),
            Err(cmds) => unknown.extend(cmds.into_iter().filter(|c| !unknown.contains(c)).collect::<Vec<_>>()),
        }
    }
    let (Some(first), Some(last)) = (edits.first(), edits.last()) else { return (0, unknown) };
    let span = first.0.start..last.0.end;
    let mut text = String::new();
    let mut pos = span.start;
    // The caret keeps its place in the text around it, or ends a formula
    // it was inside.
    let mut shift: isize = 0;
    let mut inside = None;
    for (r, new) in &edits {
        text.push_str(&src[pos..r.start]);
        text.push_str(new);
        pos = r.end;
        if inside.is_none() {
            if sel.end >= r.end {
                shift += new.len() as isize - r.len() as isize;
            } else if sel.end > r.start {
                inside = Some(r.start.saturating_add_signed(shift) + new.len());
            }
        }
    }
    text.push_str(&src[pos..span.end]);
    let caret = inside.unwrap_or(sel.end.saturating_add_signed(shift));
    let n = edits.len();
    buf.replace_with_selection(span, &text, Selection::caret(caret), EditKind::Other);
    buf.break_undo_group();
    (n, unknown)
}

/// The heading name being typed after `](#` that ends at `caret` (empty
/// right after the `#`), outside code and math.
pub fn anchor_prefix(src: &str, doc: &Document, caret: usize) -> Option<Range<usize>> {
    if matches!(context(&doc.blocks, caret), Some(Ctx::Code | Ctx::Math)) {
        return None;
    }
    let typed = src[..caret].bytes().rev().take_while(|c| !b" \t\n()[]#".contains(c)).count();
    let start = caret - typed;
    src[..start].ends_with("](#").then_some(start..caret)
}

/// The language being named after a code fence (```` ``` ```` or `~~~`)
/// that ends at `caret`, at the end of its line: letters typed so far.
pub fn fence_language_prefix(src: &str, caret: usize) -> Option<Range<usize>> {
    let ls = line_start(src, caret);
    if !src[caret..line_end(src, caret)].trim().is_empty() {
        return None;
    }
    let line = &src[ls..caret];
    let indent = line.len() - line.trim_start_matches(' ').len();
    let rest = &line[indent..];
    let fence = rest.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let n = rest.chars().take_while(|&c| c == fence).count();
    let typed = &rest[n..];
    (indent <= 3
        && n >= 3
        && !typed.is_empty()
        && typed.chars().all(|c| c.is_ascii_alphanumeric() || "+#-".contains(c)))
    .then(|| caret - typed.len()..caret)
}

/// Whether `caret` is in code or math, inline or a block, or the front
/// matter: text taken as written.
fn in_literal(doc: &Document, caret: usize) -> bool {
    fn literal(inl: &[Inline], caret: usize) -> bool {
        inl.iter().any(|i| match &i.kind {
            InlineKind::Code { .. } | InlineKind::Math { .. } => i.span.start < caret && caret < i.span.end,
            _ => literal(i.children(), caret),
        })
    }
    let mut found = false;
    each_inlines(&doc.blocks, &mut |inl| found |= literal(inl, caret));
    found
        || doc.front_matter.as_ref().is_some_and(|f| caret <= f.span.end)
        || matches!(context(&doc.blocks, caret), Some(Ctx::Code | Ctx::Math))
}

/// The path being typed as a link's or image's destination, right after
/// `](` up to `caret` (empty there), outside code and math; and whether
/// it is an image's (`![…](`).
pub fn path_prefix(src: &str, doc: &Document, caret: usize) -> Option<(Range<usize>, bool)> {
    if in_literal(doc, caret) {
        return None;
    }
    let typed = src[..caret].bytes().rev().take_while(|c| !b" \t\n()[]#<>".contains(c)).count();
    let start = caret - typed;
    if !src[..start].ends_with("](") {
        return None;
    }
    let image = src[..start - 2].rfind('[').is_some_and(|b| src[..b].ends_with('!'));
    Some((start..caret, image))
}

/// Adds a footnote: a `[^n]` marker after the selection, with `n` the next
/// unused number, and its `[^n]: ` definition at the end of the document,
/// where the caret goes. One undo step.
pub fn insert_footnote(buf: &mut Buffer) {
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
}

/// Lines up the columns of the table holding the caret, as one undo step.
/// False when the caret is in no table, or the table has more cells in a
/// row than columns (formatting would drop them).
pub fn format_table(buf: &mut Buffer, doc: &Document) -> bool {
    let src = buf.text();
    let caret = buf.selection().head;
    let Some((span, t)) = doc.blocks.iter().find_map(|b| match &b.kind {
        BlockKind::Table(t) if !t.html && b.span.start <= caret && caret <= b.span.end => Some((b.span.clone(), t)),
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

fn table_text(buf: &Buffer, doc: &Document) -> Option<TableText> {
    let src = buf.text();
    let caret = buf.selection().head;
    let (span, t) = doc.blocks.iter().find_map(|b| match &b.kind {
        BlockKind::Table(t) if !t.html && b.span.start <= caret && caret <= b.span.end => Some((b.span.clone(), t)),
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
fn write_table(buf: &mut Buffer, t: &TableText, row: usize, col: usize) {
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
    let mut tmp = Buffer::new(buf.text().to_owned());
    tmp.replace_with_selection(start..t.end, &out, Selection::caret(start), EditKind::Other);
    let doc = crate::parse(tmp.text());
    format_table(&mut tmp, &doc);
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
pub fn insert_column(buf: &mut Buffer, doc: &Document, before: bool) -> bool {
    let Some(mut t) = table_text(buf, doc) else { return false };
    let at = if before { t.col } else { t.col + 1 };
    for row in &mut t.rows {
        row.resize(t.aligns.len(), String::new());
        // Inside a merged span (`<` joins the cell on its left) the new
        // cell joins it too.
        let inside = at > 0 && row.get(at).is_some_and(|c| c.trim() == "<");
        row.insert(at, if inside { "<".to_owned() } else { String::new() });
    }
    t.aligns.insert(at, Align::None);
    let row = t.row;
    write_table(buf, &t, row, at);
    true
}

/// Removes the caret's column, unless it is the only one.
pub fn delete_column(buf: &mut Buffer, doc: &Document) -> bool {
    let Some(mut t) = table_text(buf, doc) else { return false };
    if t.aligns.len() < 2 {
        return false;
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
    write_table(buf, &t, row, col);
    true
}

/// Aligns the caret's column as `align`, or, when it is aligned so
/// already, takes the alignment off.
pub fn align_column(buf: &mut Buffer, doc: &Document, align: Align) -> bool {
    let Some(mut t) = table_text(buf, doc) else { return false };
    let a = &mut t.aligns[t.col];
    *a = if *a == align { Align::None } else { align };
    let (row, col) = (t.row, t.col);
    write_table(buf, &t, row, col);
    true
}

/// Adds an empty row above or below the caret's, with the caret in it;
/// nothing goes above the header.
pub fn insert_row(buf: &mut Buffer, doc: &Document, above: bool) -> bool {
    let Some(mut t) = table_text(buf, doc) else { return false };
    if above && t.row == 0 {
        return false;
    }
    let at = if above { t.row } else { t.row + 1 };
    t.rows.insert(at, vec![String::new(); t.aligns.len()]);
    let col = t.col;
    write_table(buf, &t, at, col);
    true
}

/// Removes the caret's body row; the header row stays.
pub fn delete_row(buf: &mut Buffer, doc: &Document) -> bool {
    let Some(mut t) = table_text(buf, doc) else { return false };
    if t.row == 0 || t.rows.len() < 2 {
        return false;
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
    write_table(buf, &t, row, col);
    true
}

fn delimiter(align: Align, w: usize) -> String {
    match align {
        Align::Left => format!(":{}", "-".repeat(w - 1)),
        Align::Right => format!("{}:", "-".repeat(w - 1)),
        Align::Center => format!(":{}:", "-".repeat(w - 2)),
        Align::None => "-".repeat(w),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    /// Applies `f` to `text` with the caret at `|` (or selection `[..]`).
    fn run(text: &str, f: impl FnOnce(&mut Buffer, &Document)) -> String {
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
        let mut buf = Buffer::new(src);
        buf.set_selection(sel);
        let doc = parse(buf.text());
        f(&mut buf, &doc);
        show(&buf)
    }

    fn show(buf: &Buffer) -> String {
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
        run(t, |b, d| newline(b, d, false))
    }

    /// Types each char of `keys` as `type_bracket` or plain typing would.
    fn typed(t: &str, keys: &str) -> String {
        run(t, |b, _| {
            for k in keys.chars() {
                let k = k.to_string();
                if !type_bracket(b, &k) {
                    b.insert(&k);
                }
            }
        })
    }

    #[test]
    fn formatting_is_pasted_outside_code_math_and_tables() {
        let src = "Text\n\n- item\n\n```\ncode\n```\n\n$$\nx\n$$\n\n| a |\n| --- |\n| b |\n";
        let doc = crate::parse(src);
        let at = |s: &str| src.find(s).unwrap() + 1;
        assert!(takes_formatting(&doc, at("Text")) && takes_formatting(&doc, at("item")));
        assert!(!takes_formatting(&doc, at("code")) && !takes_formatting(&doc, at("x\n")));
        assert!(!takes_formatting(&doc, at("b |")));
    }

    #[test]
    fn table_columns_and_rows_are_added_and_removed() {
        let t = "| Tool | Time |\n|:-----|-----:|\n| Ours | 1.2s |\n| Other | 2.8s |\n: Speed {#tbl-s}";
        let at = |needle: &str| t.replacen(needle, &format!("{needle}‸"), 1);
        assert_eq!(
            run(&at("| Ours"), |b, d| assert!(insert_column(b, d, false))),
            "| Tool  |     | Time |\n| :---- | --- | ---: |\n| Ours  | |    | 1.2s |\n| Other |     | 2.8s |\n: Speed {#tbl-s}"
        );
        assert_eq!(
            run(&at("| Tim"), |b, d| assert!(insert_column(b, d, true))),
            "| Tool  | |    | Time |\n| :---- | --- | ---: |\n| Ours  |     | 1.2s |\n| Other |     | 2.8s |\n: Speed {#tbl-s}"
        );
        assert_eq!(
            run(&at("| Tim"), |b, d| assert!(align_column(b, d, Align::Center))),
            "| Tool  | |Time |\n| :---- | :--: |\n| Ours  | 1.2s |\n| Other | 2.8s |\n: Speed {#tbl-s}"
        );
        assert!(
            run(&at("| Ours"), |b, d| assert!(align_column(b, d, Align::Left)))
                .starts_with("| Tool  | Time |\n| ----- | ---: |")
        );
        assert_eq!(run("not a ‸table", |b, d| assert!(!align_column(b, d, Align::Right))), "not a |table");
        assert_eq!(
            run(&at("| Ours"), |b, d| assert!(delete_column(b, d))),
            "| Time |\n| ---: |\n| |1.2s |\n| 2.8s |\n: Speed {#tbl-s}"
        );
        assert_eq!(
            run(&at("| Ours"), |b, d| assert!(delete_row(b, d))),
            "| Tool  | Time |\n| :---- | ---: |\n| |Other | 2.8s |\n: Speed {#tbl-s}"
        );
        // One undo restores the table.
        let mut buf = Buffer::new(at("| Ours").replace('‸', ""));
        buf.set_selection(Selection::caret(t.find("| Ours").unwrap() + 6));
        assert!(insert_column(&mut buf, &crate::parse(t), false));
        buf.undo();
        assert_eq!(buf.text(), t);
        assert_eq!(
            run(&at("| Ours"), |b, d| assert!(insert_row(b, d, true))),
            "| Tool  | Time |\n| :---- | ---: |\n| |      |      |\n| Ours  | 1.2s |\n| Other | 2.8s |\n: Speed {#tbl-s}"
        );
        assert_eq!(
            run(&at("| Tool"), |b, d| assert!(insert_row(b, d, false))),
            "| Tool  | Time |\n| :---- | ---: |\n| |      |      |\n| Ours  | 1.2s |\n| Other | 2.8s |\n: Speed {#tbl-s}"
        );
        assert_eq!(run(&at("| Tool"), |b, d| assert!(!insert_row(b, d, true))), at("| Tool").replace('‸', "|"));
        // A table of only a header keeps its `|---|` line (once dropped, the
        // table turning into text).
        assert_eq!(
            run("| a‸ | b |\n|---|---|", |b, d| assert!(insert_column(b, d, false))),
            "| a   | |    | b   |\n| --- | --- | --- |"
        );
        // Merged cells keep spanning what they spanned.
        let merged = "| a | < | c |\n|---|---|---|\n| 1‸ | 2 | 3 |";
        assert!(run(merged, |b, d| assert!(insert_column(b, d, false))).starts_with("| a   | <   | <   | c   |"));
        let m = run(&merged.replace("1‸", "1").replacen("| a ", "| a‸ ", 1), |b, d| assert!(delete_column(b, d)));
        assert!(m.starts_with("| |a   | c   |"), "{m}");
        let down = "| h | i |\n|---|---|\n| x‸ | y |\n| ^ | z |";
        let m = run(down, |b, d| assert!(delete_row(b, d)));
        assert!(m.ends_with("| |x   | z   |"), "{m}");
        // The header row stays; so does a lone column.
        assert_eq!(run(&at("| Tool"), |b, d| assert!(!delete_row(b, d))), at("| Tool").replace('‸', "|"));
        let one = "| a‸ |\n|---|\n| 1 |";
        assert_eq!(run(one, |b, d| assert!(!delete_column(b, d))), one.replace('‸', "|"));
        assert_eq!(run("text‸", |b, d| assert!(!insert_column(b, d, false))), "text|");
    }

    #[test]
    fn sections_move_past_their_siblings() {
        let doc = "# A\n\na\n\n## A1\n\nx\n\n# B‸\n\nb\n\n# C\n\nc";
        let up = |t: &str| run(t, |b, d| assert!(move_section(b, d, true)));
        let down = |t: &str| run(t, |b, d| assert!(move_section(b, d, false)));
        // A section takes its subsections along, and the caret.
        assert_eq!(up(doc), "# B|\n\nb\n\n# A\n\na\n\n## A1\n\nx\n\n# C\n\nc");
        // The last section gets a blank line to stand apart; the end keeps none.
        assert_eq!(down(doc), "# A\n\na\n\n## A1\n\nx\n\n# C\n\nc\n\n# B|\n\nb");
        assert_eq!(up(&down(doc).replace('|', "‸")), doc.replace('‸', "|"));
        // Not past the parent, nor past the edges.
        let sub = "# A\n\n## A1‸\n\nx\n\n# B\n\nb";
        assert_eq!(run(sub, |b, d| assert!(!move_section(b, d, true))), sub.replace('‸', "|"));
        assert_eq!(run(sub, |b, d| assert!(!move_section(b, d, false))), sub.replace('‸', "|"));
        let top = "Intro‸\n\n# A\n\na";
        assert_eq!(run(top, |b, d| assert!(!move_section(b, d, false))), top.replace('‸', "|"));
        // A heading-like line in code is not a heading.
        let code = "# A\n\n```\n# not\n```\n\n# B‸\n";
        assert_eq!(up(code), "# B|\n\n# A\n\n```\n# not\n```\n");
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
            let mut buf = Buffer::new(src.to_owned());
            let ok = move_section_to(&mut buf, &crate::parse(src), from, to);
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
        let mut buf = Buffer::new("# A\n\na\n\n# B\n\nb".to_owned());
        assert!(move_section_to(&mut buf, &crate::parse("# A\n\na\n\n# B\n\nb"), 8, 0));
        assert_eq!(buf.text(), "# B\n\nb\n\n# A\n\na");
        // Into itself, onto itself, or from no heading: nothing.
        for (from, to) in [(at("# A"), at("## A1")), (at("# B"), at("# B")), (at("# B"), at("# C")), (0, at("# C"))] {
            assert_eq!(drop(from, to), src, "{from} -> {to}");
        }
    }

    #[test]
    fn lines_move_up_and_down() {
        let up = |t: &str| run(t, |b, _| assert!(move_lines(b, true)));
        let down = |t: &str| run(t, |b, _| assert!(move_lines(b, false)));
        assert_eq!(up("- a\n- b‸b\n- c"), "- b|b\n- a\n- c");
        assert_eq!(down("- a‸\n- b\n- c"), "- b\n- a|\n- c");
        assert_eq!(down("| x |\n|‸ 1 |\n| 2 |"), "| x |\n| 2 |\n|| 1 |");
        // A selection moves whole, and stays selected.
        let mut buf = Buffer::new("one\ntwo\nthree\nfour".to_owned());
        buf.set_selection(Selection::new(5, 10));
        assert!(move_lines(&mut buf, false));
        assert_eq!((buf.text(), buf.selection().range()), ("one\nfour\ntwo\nthree", 10..15));
        // Ending at the next line's start, it keeps ending at a line start,
        // never past the text or inside a letter (once a crash).
        for (text, up, (a, h), moved, sel) in [
            ("one\ntwo\nthree", false, (0, 4), "two\none\nthree", 4..8),
            ("one\n…two", false, (0, 4), "…two\none", 7..10),
            ("one\ntwo\nthree", true, (4, 8), "two\none\nthree", 0..4),
        ] {
            let mut buf = Buffer::new(text.to_owned());
            buf.set_selection(Selection::new(a, h));
            assert!(move_lines(&mut buf, up));
            assert_eq!((buf.text(), buf.selection().range()), (moved, sel), "{text:?}");
        }
        // Table headers stay put; body rows move among themselves.
        let table = "| h |\n|---|\n| 1 |\n| 2 |";
        assert_eq!(run("| h‸ |\n|---|\n| 1 |", |b, _| assert!(!move_lines(b, false))), "| h| |\n|---|\n| 1 |");
        assert_eq!(run("| h |\n|:-:|\n| 1‸ |", |b, _| assert!(!move_lines(b, true))), "| h |\n|:-:|\n| 1| |");
        assert_eq!(run("| h |\n|-‸--|\n| 1 |", |b, _| assert!(!move_lines(b, false))), "| h |\n|-|--|\n| 1 |");
        assert_eq!(down(&table.replace("| 1 |", "| 1‸ |")), "| h |\n|---|\n| 2 |\n| 1| |");
        // A rule is not a table line.
        assert_eq!(up("a\n---\nb‸"), "a\nb|\n---");
        // Nothing above the first line or below the last.
        assert_eq!(run("a‸\nb", |b, _| assert!(!move_lines(b, true))), "a|\nb");
        assert_eq!(run("a\nb‸", |b, _| assert!(!move_lines(b, false))), "a\nb|");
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
    fn languages_after_fences() {
        let at = |s: &str| {
            let caret = s.find('‸').unwrap();
            let src = s.replace('‸', "");
            fence_language_prefix(&src, caret).map(|r| src[r].to_owned())
        };
        assert_eq!(at("```ru‸").as_deref(), Some("ru"));
        assert_eq!(at("text\n  ~~~~c+‸\nmore").as_deref(), Some("c+"));
        assert_eq!(at("```‸"), None);
        assert_eq!(at("```ru‸st"), None);
        assert_eq!(at("``ru‸"), None);
        assert_eq!(at("a ```ru‸"), None);
    }

    #[test]
    fn paths_in_link_destinations() {
        let at = |s: &str| {
            let caret = s.find('‸').unwrap();
            let src = s.replace('‸', "");
            path_prefix(&src, &crate::parse(&src), caret)
                .map(|(r, image)| format!("{}{}", src[r].to_owned(), if image { " (image)" } else { "" }))
        };
        assert_eq!(at("See [a](‸)").as_deref(), Some(""));
        assert_eq!(at("See [a](notes/id‸)").as_deref(), Some("notes/id"));
        assert_eq!(at("![b](img‸)").as_deref(), Some("img (image)"));
        assert_eq!(at("![b](a.png) [c](d‸)").as_deref(), Some("d"));
        assert_eq!(at("See [a](#se‸)"), None);
        assert_eq!(at("See (a‸)"), None);
        assert_eq!(at("`[a](b‸)`"), None);
    }

    #[test]
    fn brackets_wrap_a_selection() {
        let mut buf = Buffer::new("a word here".to_owned());
        buf.set_selection(Selection::new(2, 6));
        assert!(type_bracket(&mut buf, "["));
        assert_eq!((buf.text(), buf.selection().range()), ("a [word] here", 3..7));
        // Markers too: twice makes bold.
        assert!(type_bracket(&mut buf, "*") && type_bracket(&mut buf, "*"));
        assert_eq!((buf.text(), buf.selection().range()), ("a [**word**] here", 5..9));
        // Not with nothing selected, nor over lines.
        buf.set_selection(Selection::caret(0));
        assert!(!type_bracket(&mut buf, "="));
        buf = Buffer::new("a\nb".to_owned());
        buf.set_selection(Selection::new(0, 3));
        assert!(!type_bracket(&mut buf, "`"));
    }

    #[test]
    fn backspace_removes_an_empty_pair() {
        let del = |t: &str| {
            run(t, |b, _| {
                if !delete_pair(b) {
                    b.delete_backward();
                }
            })
        };
        assert_eq!(del("f(‸)"), "f|");
        assert_eq!(del("f(x‸)"), "f(|)");
        assert_eq!(del("(‸x"), "|x");
    }

    fn shift_enter(t: &str) -> String {
        run(t, |b, d| newline(b, d, true))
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
        assert_eq!(enter("  * a|"), "  * a\n  * |");
        assert_eq!(enter("1. a|"), "1. a\n2. |");
        assert_eq!(enter("9) a|"), "9) a\n10) |");
        assert_eq!(enter("- [x] a|"), "- [x] a\n- [ ] |");
        assert_eq!(enter("- ab|cd"), "- ab\n- |cd");
    }

    #[test]
    fn enter_on_empty_item_ends_list() {
        assert_eq!(enter("- a\n- |"), "- a\n|");
        assert_eq!(enter("- a\n- [ ] |"), "- a\n|");
    }

    #[test]
    fn rules_are_not_list_items() {
        assert_eq!(enter("---|"), "---\n\n|");
    }

    #[test]
    fn deleting_all_of_a_styled_text_takes_its_markers() {
        let w = |src: &str, r: Range<usize>| {
            let r = widen_deletion(&parse(src), r);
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
            let mut b = Buffer::new(src);
            move_text(&mut b, &parse(src), from, to, copy);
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
            let mut b = Buffer::new(src);
            drop_text(&mut b, to, text);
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
            let text = run(t, |b, d| killed = kill_line(b, d));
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
        assert_eq!(enter("> > a|"), "> > a\n> > |");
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
        assert_eq!(enter("```\n    x|\n```"), "```\n    x\n    |\n```");
        // Indented code stays indented, so the new line is code too.
        assert_eq!(enter("a\n\n    x|"), "a\n\n    x\n    |");
        assert_eq!(enter("a\n\n      x|\n    y"), "a\n\n      x\n      |\n    y");
        assert_eq!(enter("$$\nx|\n$$"), "$$\nx\n|\n$$");
    }

    #[test]
    fn shift_enter_in_a_table_cell_breaks_its_line() {
        let soft = |t: &str| run(t, |b, d| newline(b, d, true));
        assert_eq!(soft("| a | b |\n|---|---|\n| one‸ two | |"), "| a | b |\n|---|---|\n| one<br>| two | |");
    }

    #[test]
    fn enter_in_table_adds_a_row() {
        assert_eq!(enter("| a | b |\n|---|---|\n| 1 | 2 |‸"), "| a | b |\n|---|---|\n| 1 | 2 |\n| | |  |");
        // On the header: below the delimiter row.
        assert_eq!(enter("| a‸ | b |\n|---|---|\n| 1 | 2 |"), "| a | b |\n|---|---|\n| | |  |\n| 1 | 2 |");
        assert_eq!(enter("| a | b |‸\n|:--|--:|"), "| a | b |\n|:--|--:|\n| | |  |");
        // Mid-row: the row stays whole.
        assert_eq!(
            enter("| a | b |\n|---|---|\n| 1‸ | 2 |\n| 3 | 4 |"),
            "| a | b |\n|---|---|\n| 1 | 2 |\n| | |  |\n| 3 | 4 |"
        );
    }

    #[test]
    fn enter_replaces_selection() {
        assert_eq!(enter("a[bc]d"), "a\n\n|d");
    }

    #[test]
    fn shift_enter_inserts_hard_break() {
        assert_eq!(shift_enter("a|b"), "a\\\n|b");
        assert_eq!(shift_enter("- a|"), "- a\\\n  |");
        assert_eq!(shift_enter("> a|"), "> a\\\n> |");
    }

    #[test]
    fn enter_in_front_matter_is_plain() {
        assert_eq!(enter("---\ntitle: x|\n---\n"), "---\ntitle: x\n|\n---\n");
    }

    #[test]
    fn tab_indents_list_items() {
        assert_eq!(run("- a\n- b|", |b, d| assert!(indent(b, d, false))), "- a\n  - b|");
        assert_eq!(run("- a\n  - b|", |b, d| assert!(indent(b, d, true))), "- a\n- b|");
        assert_eq!(run("1. a\n2. b|", |b, d| assert!(indent(b, d, false))), "1. a\n   2. b|");
        assert_eq!(run("[- a\n- b]", |b, d| assert!(indent(b, d, false))), "  [- a\n  - b]");
    }

    #[test]
    fn tab_in_code_inserts_spaces() {
        assert_eq!(run("```\n|x\n```", |b, d| assert!(indent(b, d, false))), "```\n    |x\n```");
        // Shift+Tab: a selection ending in the spaces taken off its line stays
        // at that line's start, not back in the line above (once inside its
        // "é", a crash).
        let back = |t: &str| run(t, |b, d| assert!(indent(b, d, true)));
        assert_eq!(back("```\n    [aé\n  ] b\n```"), "```\n[aé\n]b\n```");
        assert_eq!(back("```\n    a[é\n      b]\n```"), "```\na[é\n  b]\n```");
    }

    #[test]
    fn tab_elsewhere_does_nothing() {
        assert_eq!(run("para|", |b, d| assert!(!indent(b, d, false))), "para|");
    }

    #[test]
    fn toggle_wrap_wraps_and_unwraps() {
        assert_eq!(run("a [b] c", |b, _| toggle_wrap(b, "**", "**")), "a **[b]** c");
        assert_eq!(run("a **[b]** c", |b, _| toggle_wrap(b, "**", "**")), "a [b] c");
        assert_eq!(run("a [**b**] c", |b, _| toggle_wrap(b, "**", "**")), "a [b] c");
        assert_eq!(run("a | c", |b, _| toggle_wrap(b, "*", "*")), "a *|* c");
    }

    #[test]
    fn wrap_is_one_undo_step() {
        let mut buf = Buffer::new("ab");
        buf.set_selection(Selection::new(0, 2));
        toggle_wrap(&mut buf, "**", "**");
        buf.undo();
        assert_eq!(buf.text(), "ab");
    }

    #[test]
    fn colors_selection() {
        assert_eq!(run("[hot]", |b, _| color(b, Color::rgb(255, 0, 0), false)), "{#ff0000}[hot]{/}");
        assert_eq!(run("[hot]", |b, _| color(b, Color::rgb(255, 255, 0), true)), "{bg:#ffff00}[hot]{/}");
    }

    #[test]
    fn links() {
        assert_eq!(run("[site]", |b, _| link(b)), "[site](|)");
    }

    #[test]
    fn headings() {
        assert_eq!(run("tit|le", |b, _| set_heading(b, 2)), "## tit|le");
        assert_eq!(run("## tit|le", |b, _| set_heading(b, 1)), "# tit|le");
        assert_eq!(run("## tit|le", |b, _| set_heading(b, 0)), "tit|le");
        assert_eq!(run("a\n#| b", |b, _| set_heading(b, 3)), "a\n### |b");
        assert_eq!(run("tit|le", |b, _| shift_heading(b, true)), "###### tit|le");
        assert_eq!(run("## tit|le", |b, _| shift_heading(b, true)), "# tit|le");
        assert_eq!(run("# tit|le", |b, _| shift_heading(b, true)), "# tit|le");
        assert_eq!(run("## tit|le", |b, _| shift_heading(b, false)), "### tit|le");
        assert_eq!(run("###### tit|le", |b, _| shift_heading(b, false)), "tit|le");
        // An underlined heading takes the `#`s, its underline gone.
        assert_eq!(run("Tit|le\n=====\n\nx", |b, _| set_heading(b, 2)), "## Tit|le\n\nx");
        assert_eq!(run("Tit|le\n---\n\nx", |b, _| set_heading(b, 0)), "Tit|le\n\nx");
        assert_eq!(run("Two\nli|nes {#s}\n---", |b, _| set_heading(b, 1)), "# Two lines {#s}|");
        assert_eq!(run("Tit|le\n---", |b, _| shift_heading(b, true)), "# Tit|le");
        assert_eq!(run("Tit|le\n===", |b, _| shift_heading(b, false)), "## Tit|le");
        assert_eq!(run("> Tit|le\n> ---", |b, _| set_heading(b, 3)), "> ### Tit|le");
        assert_eq!(run("> Two\n> li|nes\n> ---", |b, _| set_heading(b, 1)), "> # Two lines|");
        assert_eq!(run("- a\n  b|\n  --", |b, _| set_heading(b, 0)), "- a b|");
        // Indented, the caret keeps its place in the text.
        assert_eq!(run("  日|日\n===", |b, _| set_heading(b, 2)), "## 日|日");
        // A rule after a blank line is not an underline.
        assert_eq!(run("tit|le\n\n---", |b, _| set_heading(b, 2)), "## tit|le\n\n---");
        assert_eq!(run("tit|le", |b, _| shift_heading(b, false)), "tit|le");
        // An HTML heading keeps its tags and attributes; a paragraph keeps
        // its alignment.
        let h = "<h1 align=\"center\">tit|le</h1>";
        assert_eq!(run(h, |b, _| set_heading(b, 3)), "<h3 align=\"center\">tit|le</h3>");
        assert_eq!(run(h, |b, _| shift_heading(b, false)), "<h2 align=\"center\">tit|le</h2>");
        assert_eq!(run(h, |b, _| set_heading(b, 0)), "<p align=\"center\">tit|le</p>");
        assert_eq!(run("<H2>a|b</H2>", |b, _| set_heading(b, 0)), "a|b");
        assert_eq!(run("|<h2>ab</h2>", |b, _| set_heading(b, 1)), "<h1>|ab</h1>");
        assert_eq!(run("<h6>a|b</h6>", |b, _| shift_heading(b, false)), "a|b");
        assert_eq!(run("#hashtag| here", |b, _| shift_heading(b, true)), "###### #hashtag| here");
    }

    #[test]
    fn clears_formatting() {
        let clear = |t: &str| run(t, clear_formatting);
        assert_eq!(clear("a **b‸old** c"), "a b|old c");
        assert_eq!(clear("[**bold** and *it*] ==hi=="), "[bold and it] ==hi==");
        // Nested styles all go; a link and a formula stay.
        assert_eq!(clear("‸x **a *b* ~~c~~** y"), "|x **a *b* ~~c~~** y");
        assert_eq!(
            run("x **a *b* ~~c~~**‸ y", |b, d| {
                b.set_selection(Selection::new(0, 17));
                clear_formatting(b, d)
            }),
            "[x a b c] y"
        );
        assert_eq!(clear("H~2~O, m^2^, {red}r‸ed{/}"), "H~2~O, m^2^, r|ed");
        assert_eq!(
            run("~~see [the *docs*](u) and $x^2$~~ end‸", |b, d| {
                b.set_selection(Selection::new(0, 33));
                clear_formatting(b, d)
            }),
            "[see [the docs](u) and $x^2$] end"
        );
        // Code loses its backticks unless its text is markup.
        assert_eq!(clear("run `l‸s` or `*x*`"), "run l|s or `*x*`");
        assert_eq!(clear("`*x*‸`"), "`*x*|`");
        assert_eq!(clear("plain ‸text"), "plain |text");
        // HTML tags go as markers do.
        assert_eq!(clear("a <b>b‸old</b> c"), "a b|old c");
        assert_eq!(clear("x<SUP>2‸</SUP>"), "x2|");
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
    fn line_markers_toggle() {
        let mark = |t: &str, m| run(t, |b, _| toggle_line_marker(b, m));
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
        let img = |t: &str| run(t, |b, d| insert_block(b, d, "IMG"));
        assert_eq!(img("|"), "IMG|");
        assert_eq!(img("a|b"), "ab\n\nIMG|");
        assert_eq!(img("first\n\nsec|ond\n\nthird"), "first\n\nsecond\n\nIMG|\n\nthird");
        assert_eq!(img("- a|\n- b"), "- a\n- b\n\nIMG|");
        assert_eq!(img("a\nb|\nc"), "a\nb\nc\n\nIMG|");
    }

    #[test]
    fn inserts_blocks_on_a_blank_line() {
        let img = |t: &str| run(t, |b, d| insert_block(b, d, "IMG"));
        assert_eq!(img("para\n\n|"), "para\n\nIMG|");
        assert_eq!(img("para\n|\nnext"), "para\n\nIMG|\n\nnext");
        assert_eq!(img("para\n\n  |\n\nnext"), "para\n\nIMG|\n\nnext");
        assert_eq!(img("---\nt: x\n---\n|"), "---\nt: x\n---\n\nIMG|");
        assert_eq!(img("---\nt: |x\n---\nbody"), "---\nt: x\n---\n\nIMG|\n\nbody");
    }

    #[test]
    fn paste_normalizes_newlines() {
        assert_eq!(run("a|", |b, _| paste(b, "x\r\ny")), "ax\ny|");
    }

    #[test]
    fn tab_walks_table_cells() {
        let tab = |b: &mut Buffer, d: &Document| assert!(indent(b, d, false));
        let back = |b: &mut Buffer, d: &Document| assert!(indent(b, d, true));
        let t = "| a‸ | bb |\n|---|---|\n| 1 |  |";
        assert_eq!(run(t, tab), "| a | [bb] |\n|---|---|\n| 1 |  |");
        assert_eq!(run("| a | b‸b |\n|---|---|\n| 1 |  |", tab), "| a | bb |\n|---|---|\n| [1] |  |");
        assert_eq!(run("| a | bb |\n|---|---|\n| 1‸ |  |", tab), "| a | bb |\n|---|---|\n| 1 | | |");
        assert_eq!(run("| a | bb |\n|---|---|\n| 1 | b‸ |", back), "| a | bb |\n|---|---|\n| [1] | b |");
        assert_eq!(run("| a‸ | b |\n|---|---|", back), "| a| | b |\n|---|---|");
    }

    #[test]
    fn tab_past_the_last_cell_adds_a_row() {
        let tab = |b: &mut Buffer, d: &Document| assert!(indent(b, d, false));
        assert_eq!(
            run("| a | b |\n|---|---|\n| 1 | 2‸ |\n: Cap", tab),
            "| a | b |\n|---|---|\n| 1 | 2 |\n| | |  |\n: Cap"
        );
    }

    #[test]
    fn pasting_a_url_over_text_links_it() {
        let paste_url = |b: &mut Buffer, _: &Document| paste(b, " https://example.com/a?b=1\n");
        assert_eq!(run("See [the report] now", paste_url), "See [the report](https://example.com/a?b=1)| now");
        assert_eq!(run("Mail [me]", |b, _| paste(b, "mailto:a@b.c")), "Mail [me](mailto:a@b.c)|");
        // No selection, several words or a line break: plain paste.
        assert_eq!(run("Go |", |b, _| paste(b, "https://x.io")), "Go https://x.io|");
        assert_eq!(run("[a]", |b, _| paste(b, "see https://x.io")), "see https://x.io|");
        assert_eq!(run("[a\nb]", |b, _| paste(b, "https://x.io")), "https://x.io|");
        assert_eq!(run("[a]", |b, _| paste(b, "https://")), "https://|");
    }

    #[test]
    fn document_info_adds_or_finds_front_matter() {
        let info = |b: &mut Buffer, d: &Document| document_info(b, d, "2026-11-27");
        assert_eq!(run("# Report|", info), "---\ntitle: |\nauthor: \ndate: 2026-11-27\n---\n\n# Report");
        assert_eq!(run("|", info), "---\ntitle: |\nauthor: \ndate: 2026-11-27\n---\n");
        assert_eq!(run("---\ntitle: Plan\n---\n\nText|", info), "---\ntitle: [Plan]\n---\n\nText");
        assert_eq!(run("---\ntoc: true\n---\nText|", info), "---|\ntoc: true\n---\nText");
        // The result is front matter the parser reads.
        let mut buf = Buffer::new("Text");
        document_info(&mut buf, &crate::parse("Text"), "2026-11-27");
        let doc = crate::parse(buf.text());
        assert_eq!(doc.front_matter.unwrap().get("date"), Some("2026-11-27"));
    }

    #[test]
    fn latex_formulas_become_typst() {
        let run = |src: &str, sel: Range<usize>| {
            let mut buf = Buffer::new(src);
            buf.set_selection(Selection::new(sel.start, sel.end));
            let doc = crate::parse(src);
            let r = convert_latex_math(&mut buf, &doc);
            (buf.text().to_owned(), buf.selection().range(), r)
        };
        let src = "Let $\\alpha^{2}$ and $frac(a, b)$.\n\n$$\n\\frac{1}{2}\n$$\n\n- $\\sqrt{x}$\n";
        // No selection, caret in no formula: all of them; Typst ones stay.
        let (text, caret, r) = run(src, src.len()..src.len());
        assert_eq!(text, "Let $alpha^2$ and $frac(a, b)$.\n\n$$\nfrac(1, 2)\n$$\n\n- $sqrt(x)$\n");
        assert_eq!((caret, r), (text.len()..text.len(), (3, vec![])));
        // The caret in one: only that one, and the caret ends it.
        let at = src.find("1}").unwrap();
        let (text, caret, _) = run(src, at..at);
        assert!(text.contains("$\\alpha^{2}$") && text.contains("\nfrac(1, 2)\n") && text.contains("$\\sqrt{x}$"));
        assert_eq!(&text[..caret.start], "Let $\\alpha^{2}$ and $frac(a, b)$.\n\n$$\nfrac(1, 2)\n");
        // A selection: the formulas it touches.
        let (text, _, r) = run(src, 0..10);
        assert!(text.starts_with("Let $alpha^2$") && text.contains("\\frac{1}{2}"), "{text}");
        assert_eq!(r.0, 1);
        // One undo step.
        let mut buf = Buffer::new(src);
        convert_latex_math(&mut buf, &crate::parse(src));
        buf.undo();
        assert_eq!(buf.text(), src);
        // Unknown commands: that formula stays, the others convert.
        let (text, _, r) = run("$\\foo{x}$ and\n\n$$ \\beta_{1} $$", 11..11);
        assert_eq!((text.as_str(), r), ("$\\foo{x}$ and\n\n$$ beta_1 $$", (1, vec!["\\foo".to_owned()])));
    }

    #[test]
    fn finds_the_heading_name_being_typed() {
        let at = |t: &str| {
            let c = t.find('|').unwrap();
            let src = t.replacen('|', "", 1);
            anchor_prefix(&src, &crate::parse(&src), c).map(|r| src[r].to_owned())
        };
        assert_eq!(at("See [it](#|").as_deref(), Some(""));
        assert_eq!(at("See [it](#next-st|)").as_deref(), Some("next-st"));
        assert_eq!(at("See [it](https://x.org/#a|"), None);
        assert_eq!(at("See (#a|"), None);
        assert_eq!(at("See [it](#a b|"), None);
        assert_eq!(at("```\n[a](#x|\n```"), None);
    }

    #[test]
    fn finds_the_reference_being_typed() {
        let at = |t: &str| {
            let c = t.find('|').unwrap();
            let src = t.replacen('|', "", 1);
            reference_prefix(&src, &crate::parse(&src), c).map(|r| src[r].to_owned())
        };
        assert_eq!(at("See @|").as_deref(), Some(""));
        assert_eq!(at("See @tbl-sp|").as_deref(), Some("tbl-sp"));
        assert_eq!(at("(@fig|)").as_deref(), Some("fig"));
        assert_eq!(at("mail a@b|"), None);
        assert_eq!(at("See tbl|"), None);
        assert_eq!(at("```\n@x|\n```"), None);
        assert_eq!(at("$$\n@x|\n$$"), None);
    }

    #[test]
    fn finds_the_emoji_shortcode_being_typed() {
        let at = |t: &str| {
            let c = t.find('|').unwrap();
            let src = t.replacen('|', "", 1);
            emoji_prefix(&src, &crate::parse(&src), c).map(|r| src[r].to_owned())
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
        assert_eq!(at("---\ntitle: x :ta|\n---\nText"), None);
    }

    #[test]
    fn footnotes_take_the_next_number() {
        assert_eq!(run("Claim|.\n", |b, _| insert_footnote(b)), "Claim[^1].\n\n[^1]: |");
        assert_eq!(
            run("A[^1] B|\n\n[^1]: one\n[^note]: x\n", |b, _| insert_footnote(b)),
            "A[^1] B[^2]\n\n[^1]: one\n[^note]: x\n\n[^2]: |"
        );
        assert_eq!(run("[word]", |b, _| insert_footnote(b)), "word[^1]\n\n[^1]: |");
    }

    #[test]
    fn inserted_blocks_can_select_inside() {
        let mut buf = Buffer::new("Intro|");
        buf.set_selection(Selection::caret(5));
        let doc = parse(buf.text());
        insert_block_selecting(&mut buf, &doc, "$$\nx\n$$", 3..4);
        assert_eq!(show(&buf), "Intro|\n\n$$\n[x]\n$$");
    }

    fn format(src: &str, caret: usize) -> (bool, String, usize) {
        let mut buf = Buffer::new(src);
        buf.set_selection(Selection::caret(caret));
        let doc = parse(buf.text());
        let ok = format_table(&mut buf, &doc);
        (ok, buf.text().to_owned(), buf.selection().head)
    }

    #[test]
    fn formats_tables() {
        let src = "Intro\n\n|Tool|Time|Note|\n|:-|-:|:-:|\n|Ours|1.2s|fast|\n|Theirs|10s|\n: Speed {#tbl}\n\nAfter";
        let caret = src.find("Theirs").unwrap() + 2;
        let (ok, text, at) = format(src, caret);
        assert!(ok);
        assert_eq!(
            text,
            "Intro\n\n| Tool   | Time | Note |\n| :----- | ---: | :--: |\n| Ours   | 1.2s | fast |\n| Theirs |  10s |      |\n: Speed {#tbl}\n\nAfter"
        );
        assert_eq!(&text[at - 2..at + 4], "Theirs", "the caret stays in its cell");
        // Already formatted: nothing to undo.
        let mut buf = Buffer::new(text.clone());
        buf.set_selection(Selection::caret(at));
        assert!(format_table(&mut buf, &parse(&text)));
        assert!(!buf.can_undo());
        // An HTML table is no pipe table to line up, nor Enter a new row.
        let html = "<table>\n<tr><td>a</td><td>b</td></tr>\n</table>";
        assert_eq!(format(html, 12), (false, html.to_owned(), 12));
        assert!(!matches!(context(&parse(html).blocks, 12), Some(Ctx::Table)));
    }

    #[test]
    fn a_caret_outside_the_cells_stays_off_letters() {
        // On the `|` after "é" the old offset lands inside the "é" that the
        // new spacing moves under it (once a crash). A table of only a header
        // keeps its `|---|` line (once dropped).
        let src = "aé|b\n-|-\n";
        let (ok, text, at) = format(src, src.find('|').unwrap());
        assert!(ok);
        assert_eq!(text, "| aé  | b   |\n| --- | --- |\n");
        assert!(text.is_char_boundary(at), "{at}");
    }

    #[test]
    fn keeps_escaped_pipes_and_wide_text() {
        let (ok, text, _) = format("a|b\n-|-\n`x|y`|é\\|\n", 0);
        assert!(ok);
        assert_eq!(text, "| a     | b   |\n| ----- | --- |\n| `x|y` | é\\| |\n");
    }

    #[test]
    fn leaves_tables_with_extra_cells_and_other_blocks_alone() {
        let src = "| a | b |\n|---|---|\n| 1 | 2 | 3 |";
        assert_eq!(format(src, 0), (false, src.to_owned(), 0));
        assert!(!format("text", 0).0);
    }
}
