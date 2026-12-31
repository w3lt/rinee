//! The text of a table's cell. Whatever is done to it, the table keeps its
//! cells: a character that would change them gets a `\`, which the cell
//! doesn't show.

use std::ops::Range;

use rinc::ast::{BlockKind, CellPlace, Inline, InlineKind, each_inline, plain_text};
use rinc::scope::ScopeKind;

use super::{Rect, cell_at, table_at};
use crate::session::{Change, Edit, EditKind, Intent, Replace, Selection, State};

/// What text is read after, so that it is a paragraph's.
const BEFORE: &str = "x ";

/// How text put in a cell is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum As {
    /// Typed: each character is itself, a `\\` too.
    Typed,
    /// Rin, as pasted or completed: a `\\` escapes.
    Rin,
}

/// A character a cell shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Char {
    c: char,
    /// Whether a `\\` that doesn't show is before it.
    escaped: bool,
}

/// A cell's source as what it shows, a character each. In code, formulas
/// and commands a `\\` shows as any character does.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Chars(Vec<Char>);

impl Chars {
    /// Of a cell's source.
    fn of(cell: &str) -> Chars {
        Chars::with(cell, &Read::of(cell).escapes)
    }

    /// Of text to go in a cell, as a paragraph would read it.
    fn of_text(text: &str) -> Chars {
        let a = rinc::analyze(format!("{BEFORE}{text}"));
        let mut escapes = Vec::new();
        each_inline(&a.document().blocks, &mut |i| {
            if matches!(i.kind, InlineKind::Escape(_)) {
                escapes.push(i.span.start - BEFORE.len());
            }
        });
        Chars::with(text, &escapes)
    }

    /// Of `text`, the `\\` at `escapes` not showing.
    fn with(text: &str, escapes: &[usize]) -> Chars {
        let mut escaped = false;
        let mut out = Vec::with_capacity(text.len());
        for (i, c) in text.char_indices() {
            if !escaped && escapes.binary_search(&i).is_ok() {
                escaped = true;
                continue;
            }
            out.push(Char { c, escaped });
            escaped = false;
        }
        Chars(out)
    }

    /// Its source.
    fn source(&self) -> String {
        let mut out = String::with_capacity(self.0.len() + 8);
        for Char { c, escaped } in &self.0 {
            if *escaped {
                out.push('\\');
            }
            out.push(*c);
        }
        out
    }

    /// Where character `i` starts in its source, its hidden `\\` included.
    fn offset(&self, i: usize) -> usize {
        self.0[..i].iter().map(|c| c.c.len_utf8() + usize::from(c.escaped)).sum()
    }

    /// The character at `offset` of its source, or the one `offset` is in.
    fn index(&self, offset: usize) -> usize {
        let mut end = 0;
        let before = self.0.iter().take_while(|c| {
            end += c.c.len_utf8() + usize::from(c.escaped);
            end <= offset
        });
        before.count()
    }

    fn is_blank(&self) -> bool {
        self.0.iter().all(|c| c.c.is_whitespace())
    }

    /// With each `\\` the cell needs, so that it is one cell and shows what
    /// it does here; and without those it no longer does.
    fn settled(mut self) -> Chars {
        // Those that must stay escaped, though code or an address has them.
        let mut needed = vec![false; self.0.len()];
        for _ in 0..3 * self.0.len() + 4 {
            let source = self.source();
            if let Some(i) = self.must_be_escaped(&source) {
                self.0[i].escaped = true;
                continue;
            }
            let read = Read::of(&source);
            if !read.sound {
                let mut any = false;
                for mut i in self.indices(&read.faults) {
                    // A `\` that shows, before it, took the one that hides.
                    while self.0[i].escaped && i > 0 && self.0[i - 1].c == '\\' {
                        i -= 1;
                    }
                    // Code starts with the first of its marks: the `\` would
                    // be in it before another.
                    let mark = Char { c: '`', escaped: false };
                    while self.0[i] == mark && i > 0 && self.0[i - 1] == mark {
                        i -= 1;
                    }
                    any |= !self.0[i].escaped;
                    (self.0[i].escaped, needed[i]) = (true, true);
                }
                if any {
                    continue;
                }
                break;
            }
            let starts = self.starts();
            // One that shows would now hide, as would the next of its run.
            let shows = |i: &usize| !self.0[*i].escaped && read.escapes.binary_search(&starts[*i]).is_ok();
            if let Some(i) = (0..self.0.len()).find(|i| self.0[*i].c == '\\' && shows(i)) {
                self.0[i..].iter_mut().take_while(|c| c.c == '\\').for_each(|c| c.escaped = true);
                continue;
            }
            // One that hides would now show.
            let hides = |i: &usize| self.0[*i].escaped && !needed[*i] && read.is_raw(starts[*i]);
            let Some(i) = (0..self.0.len()).find(hides) else { return self };
            self.0[i].escaped = false;
            if !Read::of(&self.source()).sound {
                (self.0[i].escaped, needed[i]) = (true, true);
            }
        }
        // Never so far, with every character plain.
        self.0.iter_mut().for_each(|c| c.escaped = c.c.is_ascii_punctuation());
        self
    }

    /// [`index`](Self::index) of each of `offsets`, which are in order.
    fn indices(&self, offsets: &[usize]) -> Vec<usize> {
        let starts = self.starts();
        offsets.iter().map(|at| starts.partition_point(|s| s <= at).saturating_sub(1)).collect()
    }

    fn starts(&self) -> Vec<usize> {
        let mut at = 0;
        let start = |c: &Char| {
            let start = at;
            at += c.c.len_utf8() + usize::from(c.escaped);
            start
        };
        self.0.iter().map(start).collect()
    }

    /// The character that makes `source`, this one's, something else than a
    /// cell's text wherever it stands: a cell of only `<` or `^`, and a
    /// line starting as a row or the end of a block.
    fn must_be_escaped(&self, source: &str) -> Option<usize> {
        if matches!(source.trim(), "<" | "^") {
            return self.0.iter().position(|c| !c.c.is_whitespace());
        }
        let line = source
            .match_indices('\n')
            .map(|(i, _)| i + 1)
            .find(|&i| ["@row(", "@header(", "@end("].iter().any(|name| source[i..].starts_with(name)))?;
        Some(self.index(line))
    }

    /// Whether it is sound as it is.
    fn is_sound(&self) -> bool {
        Read::of(&self.source()).sound
    }

    /// Types `c` at `at`; returns where the caret is then.
    fn type_char(&mut self, at: usize, c: char) -> usize {
        if !c.is_ascii_punctuation() {
            self.0.insert(at, Char { c, escaped: false });
            return at + 1;
        }
        if c == '\\' {
            let source = self.source();
            let offset = self.offset(at);
            let raw = Read::of(&source).contents.into_iter().find(|(r, _)| r.start <= offset && offset <= r.end);
            // `\$` would leave a formula open.
            let twice = raw.as_ref().is_some_and(|(r, math)| *math && offset == r.end);
            let typed = Char { c, escaped: raw.is_none() };
            self.0.splice(at..at, std::iter::repeat_n(typed, 1 + usize::from(twice)));
            *self = self.clone().settled();
            return at + 1 + usize::from(twice);
        }
        self.0.insert(at, Char { c, escaped: false });
        if !Read::of(&self.source()).closed {
            let mut plain = self.clone();
            plain.0[at].escaped = true;
            if plain.is_sound() {
                *self = if c == ')' { plain.paired(at).unwrap_or(plain) } else { plain };
            }
        }
        if c == '>'
            && let Some(link) = self.paired(at)
        {
            *self = link;
        }
        *self = self.clone().settled();
        at + 1
    }

    /// With the character at `close` closing the nearest like it, or the
    /// nearest `(` or `<`, that is escaped before it, if the two then make a
    /// formula, code, parentheses or an address.
    fn paired(&self, close: usize) -> Option<Chars> {
        let closer = self.0[close].c;
        let opener = match closer {
            ')' => '(',
            '>' => '<',
            c => c,
        };
        let open = (0..close).rev().find(|&i| self.0[i] == Char { c: opener, escaped: true })?;
        let mut out = self.clone();
        for (i, c) in out.0[open..=close].iter_mut().enumerate() {
            // What was escaped only for the pair being open.
            if i == 0 || open + i == close || closer != ')' || c.c == ';' {
                c.escaped = false;
            }
        }
        if !out.is_sound() {
            return None;
        }
        let out = out.settled();
        if out.0[open].escaped || out.0[close].escaped {
            return None;
        }
        let (from, to) = (out.offset(open), out.offset(close + 1));
        let made = match closer {
            ')' => true,
            '>' => Read::of(&out.source()).is_raw(from),
            _ => Read::of(&out.source()).whole.contains(&(from..to)),
        };
        made.then_some(out)
    }
}

/// How a cell's source reads on its own, followed by another cell.
struct Read {
    /// Whether it is one cell, and leaves nothing open.
    closed: bool,
    /// And is one whatever the cell after it holds.
    sound: bool,
    /// Where each `\\` that escapes is.
    escapes: Vec<usize>,
    /// What shows as it is written: code, formulas, commands, addresses.
    raw: Vec<Range<usize>>,
    /// Its code and formulas, whole.
    whole: Vec<Range<usize>>,
    /// Their contents, and whether a formula's.
    contents: Vec<(Range<usize>, bool)>,
    /// The characters to escape for it to be sound, if any is found.
    faults: Vec<usize>,
}

impl Read {
    fn of(cell: &str) -> Read {
        const BEFORE: &str = "@table()\n@header(";
        let a = rinc::analyze(format!("{BEFORE}{cell}; Z)\n@end(table)"));
        let at = |pos: usize| pos.saturating_sub(BEFORE.len());
        let within = |r: &Range<usize>| at(r.start)..at(r.end);
        let mut read = Read {
            closed: false,
            sound: false,
            escapes: Vec::new(),
            raw: Vec::new(),
            whole: Vec::new(),
            contents: Vec::new(),
            faults: Vec::new(),
        };
        let open = |kind: ScopeKind| {
            use ScopeKind::*;
            matches!(kind, Code | Math | Citation | Reference | Destination | Autolink)
        };
        let scopes = a.scopes().iter();
        let unclosed = scopes.filter(|s| open(s.kind) && s.is_unclosed()).map(|s| at(s.open.end) - 1).min();
        let row = a.document().blocks.first().and_then(|b| match &b.kind {
            BlockKind::Table(t) => t.grid().and_then(|g| g.rows.first().filter(|_| g.rows.len() == 1)),
            _ => None,
        });
        let Some(row) = row else { return read };
        for cell in &row.cells {
            read.inlines(&cell.content, &within);
        }
        let first = within(&row.cells[0].extent);
        let last = row.cells.last().map(|c| &a.text()[c.span.clone()]);
        read.closed = unclosed.is_none() && row.cells.len() == 2 && first.end == cell.len() && last == Some("Z");
        let reaching = if read.closed { reaching(cell) } else { None };
        read.sound = read.closed && reaching.is_none();
        // Each `;` at once, or a long text would be read again for every one.
        let ends = row.cells.iter().map(|c| at(c.extent.end)).filter(|end| *end < cell.len());
        let fault = if read.closed {
            reaching
        } else if unclosed.is_some() {
            unclosed
        } else if first.end < cell.len() {
            read.faults = ends.collect();
            return read;
        } else if cell.ends_with('\\') && !cell.len().checked_sub(2).is_some_and(|i| read.escapes.contains(&i)) {
            Some(cell.len() - 1)
        } else {
            read.faults = read.left_open(cell);
            return read;
        };
        read.faults.extend(fault);
        read
    }

    fn inlines(&mut self, inlines: &[Inline], within: &impl Fn(&Range<usize>) -> Range<usize>) {
        for i in inlines {
            let span = within(&i.span);
            match &i.kind {
                InlineKind::Escape(_) => self.escapes.push(span.start),
                InlineKind::Code { content, .. } | InlineKind::Math { content, .. } => {
                    self.contents.push((within(content), matches!(i.kind, InlineKind::Math { .. })));
                    self.raw.push(span.clone());
                    self.whole.push(span);
                }
                InlineKind::Ref(_) | InlineKind::Cite(_) | InlineKind::FootnoteRef(_) => self.raw.push(span),
                InlineKind::Link { children, .. } => {
                    let text = children.first().map_or(span.start, |c| within(&c.span).start);
                    let end = children.last().map_or(span.start, |c| within(&c.span).end);
                    self.raw.extend([span.start..text, end..span.end]);
                }
                _ => {}
            }
            self.inlines(i.children(), within);
        }
    }

    fn is_raw(&self, pos: usize) -> bool {
        self.raw.iter().any(|r| r.contains(&pos))
    }

    /// Each `(` of `cell`'s text that no `)` closes, in order.
    fn left_open(&self, cell: &str) -> Vec<usize> {
        let mut open = Vec::new();
        let mut text = vec![true; cell.len() + 1];
        self.raw.iter().for_each(|r| text[r.start.min(cell.len())..r.end.min(cell.len())].fill(false));
        self.escapes.iter().filter(|e| **e < cell.len()).for_each(|e| text[e + 1] = false);
        for (i, c) in cell.char_indices().filter(|(i, _)| text[*i]) {
            match c {
                '(' => open.push(i),
                ')' => drop(open.pop()),
                _ => {}
            }
        }
        open
    }
}

/// Where the address of `cell`, closed as it is, starts that the text of a
/// cell after it could end: it is read as far as its line goes.
fn reaching(cell: &str) -> Option<usize> {
    use ScopeKind::{Autolink, Destination};
    if !cell.contains("](") && !cell.contains('<') {
        return None;
    }
    [";)", ";\")", "; \")", ";>"].iter().find_map(|after| {
        const BEFORE: &str = "@table()\n@header(";
        let a = rinc::analyze(format!("{BEFORE}{cell}{after})\n@end(table)"));
        let end = BEFORE.len() + cell.len();
        let mut scopes = a.scopes().iter().filter(|s| matches!(s.kind, Destination | Autolink));
        scopes.find(|s| s.open.start < end && s.end() > end).map(|s| s.open.start - BEFORE.len())
    })
}

/// A cell being changed: what it shows, and between which of its characters
/// the selection's ends are.
struct Draft<'a> {
    st: &'a State,
    extent: Range<usize>,
    /// What was replaced, of the cell's source.
    from: Range<usize>,
    chars: Chars,
    sel: [usize; 2],
    /// Whether it had text, and is not the row's first.
    was_blank: bool,
    spaced: bool,
}

impl Draft<'_> {
    /// The edit that makes the cell this, if it changes it.
    fn edit(mut self, kind: EditKind) -> Edit {
        let old = &self.st.text()[self.extent.clone()];
        if (self.was_blank || self.chars.is_blank()) && !self.chars.0.iter().any(|c| c.c == '\n') {
            self.space();
        }
        let new = self.chars.source();
        // Not among the spaces before its text, which don't show; an empty
        // cell is one place, before them.
        let lead = self.chars.0.iter().take_while(|c| c.c.is_whitespace()).count();
        let blank = self.chars.is_blank();
        let shown = |i: usize| if blank { 0 } else { self.chars.offset(i.max(lead)) };
        let after = self.sel.map(|i| self.extent.start + shown(i));
        let after = Selection::new(after[0], after[1]);
        let Range { start, end } = if self.was_blank { 0..old.len() } else { self.from };
        let tail = old.len() - end;
        // As it was made, so that typing goes on in the undo step before.
        if new.len() >= start + tail && new.starts_with(&old[..start]) && new.ends_with(&old[end..]) {
            let text = new[start..new.len() - tail].to_owned();
            let range = self.extent.start + start..self.extent.start + end;
            if let Ok(change) = Change::at(self.st, vec![Replace { range, text }], after) {
                return Edit { change, kind };
            }
        }
        let text = self.st.text();
        let whole = [&text[..self.extent.start], &new, &text[self.extent.end..]].concat();
        Edit { change: Change::between(self.st, &whole, Intent::At { after }), kind: EditKind::Other }
    }

    /// Makes what a cell that was empty has before its text one space, and
    /// an empty cell one space or none.
    fn space(&mut self) {
        let lead = self.chars.0.iter().take_while(|c| c.c.is_whitespace()).count();
        let blank = self.chars.is_blank();
        let keep = if blank { lead.min(1) } else { usize::from(self.spaced) };
        let space = Char { c: ' ', escaped: false };
        self.chars.0.splice(..lead, std::iter::repeat_n(space, keep));
        self.sel = self.sel.map(|i| if i <= lead { keep } else { i - lead + keep });
    }
}

/// `text` for a cell, on one line; not the tabs and line breaks at its ends,
/// nor the spaces beside them.
fn one_line(text: &str) -> String {
    let breaks = ['\t', '\n', '\r'];
    let mut out = String::with_capacity(text.len());
    let last = text.split(breaks).count() - 1;
    for (i, part) in text.split(breaks).enumerate() {
        // The spaces beside a break are part of it.
        let part = if i > 0 { part.trim_start() } else { part };
        let part = if i < last { part.trim_end() } else { part };
        if part.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(part);
    }
    out
}

/// The text of a cell, with each `\\` it needs to be one.
pub(super) fn settled(cell: &str) -> String {
    Chars::of(cell).settled().source()
}

/// Where `offset` of the text of a cell, `old`, is once it is `new`, which
/// shows the same: by the same character.
pub(super) fn carried(old: &str, new: &str, offset: usize) -> usize {
    match offset.checked_sub(old.len()) {
        _ if old == new => offset,
        Some(past) => new.len() + past,
        None => {
            let new = Chars::of(new);
            new.offset(Chars::of(old).index(offset).min(new.0.len()))
        }
    }
}

/// The text of a cell, to be before another one than it was.
pub(super) fn bounded(cell: String) -> String {
    if reaching(&cell).is_some() { settled(&cell) } else { cell }
}

/// Puts `text` over `range`, which is in one cell, the caret after it;
/// `None` if it is in none.
pub fn put(st: &State, range: Range<usize>, text: &str, how: As, kind: EditKind) -> Option<Edit> {
    let (slot, cell) = cell_at(st, range.start).filter(|(_, c)| range.end <= c.extent.end)?;
    let text = one_line(text);
    let extent = cell.extent.clone();
    let from = range.start - extent.start..range.end - extent.start;
    let old = &st.text()[extent.clone()];
    let was_blank = cell.span.is_empty();
    // Spaces before a cell's text don't show.
    if text.trim().is_empty() && range.is_empty() && (was_blank || range.start <= cell.span.start) {
        let change = Change::at(st, Vec::new(), st.selection());
        return change.ok().map(|change| Edit { change, kind });
    }
    if !Read::of(old).closed {
        return Some(crate::edit::replace(st, range, &text));
    }
    let mut chars = Chars::of(old);
    let (mut at, end) = (chars.index(from.start), chars.index(from.end));
    if was_blank {
        // After its spaces, on its last line.
        at = chars.0.len();
    } else {
        chars.0.drain(at..end);
    }
    match how {
        As::Typed => {
            // Between two ` with nothing else, it is code.
            let mark = Some(&Char { c: '`', escaped: true });
            let start = at;
            for c in text.chars() {
                at = chars.type_char(at, c);
            }
            let between = start > 0 && chars.0.get(start - 1) == mark && chars.0.get(at) == mark;
            if between && let Some(code) = Some(&text).filter(|t| !t.contains('`')).and_then(|_| chars.paired(at)) {
                chars = code;
            }
        }
        As::Rin => {
            let put = Chars::of_text(&text).0;
            let after = at + put.len();
            chars.0.splice(at..at, put);
            at = after;
        }
    }
    let chars = chars.settled();
    Some(Draft { st, extent, from, chars, sel: [at; 2], was_blank, spaced: slot.column > 0 }.edit(kind))
}

/// After a `$` or a `` ` `` was typed: with the nearest like it before it
/// that is text, it makes a formula or code, if it can. A step of its own,
/// so that undoing it leaves both as text.
pub fn pair(st: &State) -> Option<Edit> {
    let caret = Some(st.selection()).filter(|s| s.is_empty() && s.cells.is_none())?.head;
    let (slot, cell) = cell_at(st, caret)?;
    let extent = cell.extent.clone();
    let chars = Chars::of(&st.text()[extent.clone()]);
    let at = chars.index(caret - extent.start);
    let close = at.checked_sub(1)?;
    if !chars.0[close].escaped || !matches!(chars.0[close].c, '$' | '`') {
        return None;
    }
    let chars = chars.paired(close)?;
    let from = 0..extent.len();
    Some(
        Draft { st, extent, from, chars, sel: [at; 2], was_blank: false, spaced: slot.column > 0 }
            .edit(EditKind::Other),
    )
}

/// Pastes `text` over the selection of a cell's text, as
/// [`paste`](crate::edit::paste) does elsewhere, on one line; `None` if it is
/// in no cell.
pub fn paste(st: &State, text: &str) -> Option<Edit> {
    let range = st.selection().range();
    cell_at(st, range.start).filter(|(_, c)| range.end <= c.extent.end)?;
    if !range.is_empty() && crate::edit::is_url(text.trim()) {
        return Some(guard(st, crate::edit::paste(st, text)));
    }
    put(st, range, text, As::Rin, EditKind::Other)
}

/// Deletes the two `` ` `` round the caret in a cell: with nothing between
/// them they are text, not code. `None` if it isn't between two.
pub fn delete_empty_code(st: &State) -> Option<Edit> {
    let caret = Some(st.selection()).filter(|s| s.is_empty() && s.cells.is_none())?.head;
    let (_, cell) = cell_at(st, caret)?;
    let extent = &cell.extent;
    let chars = Chars::of(&st.text()[extent.clone()]);
    let at = chars.index(caret - extent.start);
    let mark = Char { c: '`', escaped: true };
    let first = at.checked_sub(1).filter(|&i| chars.0[i] == mark && chars.0.get(at) == Some(&mark))?;
    let range = extent.start + chars.offset(first)..extent.start + chars.offset(at + 1);
    delete(st, range, EditKind::Other).flatten()
}

/// Types a bracket as [`type_bracket`](crate::edit::type_bracket) does,
/// where a cell's text is all there is. `None` if it types none, or the
/// caret is in no cell.
pub fn bracket(st: &State, typed: &str) -> Option<Edit> {
    let sel = st.selection().range();
    let extent = cell_at(st, sel.start).map(|(_, c)| c.extent.clone()).filter(|e| sel.end <= e.end)?;
    crate::edit::type_bracket_in(st, extent, typed).map(|e| guard(st, e))
}

/// Deletes the empty pair of brackets round the caret, if it is one of a
/// cell's text.
pub fn delete_pair(st: &State) -> Option<Edit> {
    let extent = cell_at(st, st.selection().head)?.1.extent.clone();
    crate::edit::delete_pair_in(st, extent).map(|e| guard(st, e))
}

/// Moves the text of `from` to `to`, or copies it, when one of them is in a
/// cell and the other isn't in the same: each cell gets what
/// [`put`] and [`delete`] would do to it. `None` otherwise.
pub fn moved(st: &State, from: Range<usize>, to: usize, copy: bool) -> Option<Edit> {
    let source = cell_at(st, from.start).map(|(_, c)| c.extent.clone()).filter(|e| from.end <= e.end);
    let target = cell_at(st, to).map(|(_, c)| c.extent.clone());
    if source == target || from.is_empty() || (from.start <= to && to <= from.end) {
        return None;
    }
    let text = match source {
        Some(_) => copied(st, from.clone()),
        None => st.text()[from.clone()].to_owned(),
    };
    let put = match target {
        Some(_) => put(st, to..to, &text, As::Rin, EditKind::Other)?,
        None => crate::edit::replace(st, to..to, &text),
    };
    let taken = match source {
        _ if copy => None,
        Some(_) => delete_at(st, from.start, from, EditKind::Other)?,
        None => {
            let from = crate::edit::widen_deletion(st.analysis().document(), from);
            Some(crate::edit::replace(st, from, ""))
        }
    };
    let taken = taken.map_or(Vec::new(), |e| e.change.edits().to_vec());
    let mut caret = put.change.after(st.selection()).head;
    for e in taken.iter().filter(|e| e.range.end <= to) {
        caret = caret + e.text.len() - e.range.len();
    }
    let mut edits = put.change.edits().to_vec();
    edits.extend(taken);
    edits.sort_by_key(|e| e.range.start);
    let change = Change::at(st, edits, Selection::caret(caret)).ok()?;
    Some(Edit { change, kind: EditKind::Other })
}

/// Deletes what of `range` is text of the cell the caret is in; the spaces
/// around it stay. `None` if it is in none, and `Some(None)` when there is
/// nothing to delete.
pub fn delete(st: &State, range: Range<usize>, kind: EditKind) -> Option<Option<Edit>> {
    delete_at(st, st.selection().head, range, kind)
}

/// [`delete`], in the cell `head` is in.
fn delete_at(st: &State, head: usize, range: Range<usize>, kind: EditKind) -> Option<Option<Edit>> {
    let (slot, cell) = cell_at(st, head)?;
    let extent = cell.extent.clone();
    let shown = cell.span.start..cell.span.end.max(head.min(extent.end)).max(range.end.min(extent.end));
    let (start, end) = (range.start.max(shown.start), range.end.min(shown.end));
    if start >= end || cell.span.is_empty() {
        return Some(None);
    }
    let old = &st.text()[extent.clone()];
    if !Read::of(old).closed {
        let mut buf = crate::edit::Scratch::new(st);
        buf.replace(start..end, "", kind);
        return Some(Some(buf.edit(st)));
    }
    let mut chars = Chars::of(old);
    let (at, to) = (chars.index(start - extent.start), chars.index(end - extent.start));
    let from = chars.offset(at)..chars.offset(to);
    chars.0.drain(at..to);
    let chars = chars.settled();
    let draft = Draft { st, extent, from, chars, sel: [at; 2], was_blank: false, spaced: slot.column > 0 };
    Some(Some(draft.edit(kind)))
}

/// Deletes the character before the caret, or after it: a line break and
/// the spaces around it, which show as one space, as one. `None` if the
/// caret is in no cell, and `Some(None)` at the edge of its text.
pub fn delete_step(st: &State, back: bool) -> Option<Option<Edit>> {
    let caret = place(st, st.selection().head);
    let (_, cell) = cell_at(st, caret)?;
    let (extent, text) = (cell.extent.clone(), st.text());
    let chars = Chars::of(&text[extent.clone()]);
    let at = chars.index(caret - extent.start);
    let (first, last) = (chars.index(cell.span.start - extent.start), chars.index(cell.span.end - extent.start));
    let (from, to) =
        if back { (at.saturating_sub(1).max(first), at) } else { (at.max(first), (at.max(first) + 1).min(last)) };
    if from >= to || cell.span.is_empty() {
        return Some(None);
    }
    let space = |i: &usize| chars.0[*i].c.is_whitespace();
    let run = (0..from).rev().take_while(space).last().unwrap_or(from)
        ..(to..chars.0.len()).take_while(space).last().map_or(to, |i| i + 1);
    let broken = space(&from) && chars.0[run.clone()].iter().any(|c| c.c == '\n') && run.end <= last;
    let (from, to) = if broken { (run.start, run.end) } else { (from, to) };
    let range = extent.start + chars.offset(from)..extent.start + chars.offset(to);
    delete(st, range, if back { EditKind::Deleting } else { EditKind::Other })
}

/// `edit`, made by a command that knows nothing of cells, with each `\\` the
/// cell it changes needs then; as it is when it changes no cell, or more
/// than one's text.
pub fn guard(st: &State, edit: Edit) -> Edit {
    guarded(st, &edit).unwrap_or(edit)
}

fn guarded(st: &State, edit: &Edit) -> Option<Edit> {
    let edits = edit.change.edits();
    let (first, last) = (edits.first()?, edits.last()?);
    let (slot, cell) = cell_at(st, first.range.start).filter(|(_, c)| last.range.end <= c.extent.end)?;
    let extent = cell.extent.clone();
    let old = &st.text()[extent.clone()];
    if !Read::of(old).closed {
        return None;
    }
    let was = Chars::of(old);
    let (mut chars, mut pos) = (Vec::new(), 0);
    for e in edits {
        let [start, end] = [e.range.start, e.range.end].map(|p| was.index(p - extent.start));
        chars.extend_from_slice(&was.0[pos..start]);
        // What it wraps is still what the cell shows.
        let kept = &old[e.range.start - extent.start..e.range.end - extent.start];
        match e.text.split_once(kept).filter(|_| !kept.is_empty()) {
            Some((before, after)) => {
                chars.extend(Chars::of_text(before).0);
                chars.extend_from_slice(&was.0[start..end]);
                chars.extend(Chars::of_text(after).0);
            }
            None => chars.extend(Chars::of_text(&one_line(&e.text)).0),
        }
        pos = end;
    }
    chars.extend_from_slice(&was.0[pos..]);
    let raw = Chars(chars);
    let after = edit.change.after(st.selection());
    let sel = [after.anchor, after.head].map(|p| raw.index(p.saturating_sub(extent.start)));
    let from = first.range.start - extent.start..last.range.end - extent.start;
    let was_blank = cell.span.is_empty();
    let draft = Draft { st, extent, from, chars: raw.settled(), sel, was_blank, spaced: slot.column > 0 };
    Some(draft.edit(edit.kind))
}

/// `pos`, or, in a cell, the place it shows as: before a `\\` that doesn't
/// show rather than after it, and after a line break and the spaces around
/// it rather than among them. The spaces before a cell's text don't show,
/// and an empty cell is one place.
pub fn place(st: &State, pos: usize) -> usize {
    fn find(inlines: &[Inline], pos: usize) -> Option<usize> {
        let i = inlines.iter().find(|i| i.span.start < pos && pos < i.span.end)?;
        match i.kind {
            InlineKind::Escape(_) => Some(i.span.start),
            InlineKind::SoftBreak => Some(i.span.end),
            _ => find(i.children(), pos),
        }
    }
    let Some((_, cell)) = cell_at(st, pos) else { return pos };
    if pos < cell.span.start || cell.span.is_empty() {
        return cell.span.start;
    }
    find(&cell.content, pos).unwrap_or(pos)
}

/// `range` of a cell's text, to go elsewhere: on one line, and without the
/// `\\` that only a cell needs, unless a paragraph would then read it as
/// something else.
pub fn copied(st: &State, range: Range<usize>) -> String {
    let Some((_, cell)) = cell_at(st, range.start) else { return st.text()[range].to_owned() };
    let extent = &cell.extent;
    let chars = Chars::of(&st.text()[extent.clone()]);
    let [start, end] = [range.start, range.end].map(|p| chars.index(p.min(extent.end) - extent.start));
    let mut out = Chars(chars.0[start..end].to_vec());
    let kept = out.source();
    out.0.iter_mut().filter(|c| matches!(c.c, ';' | '(' | ')' | '<')).for_each(|c| c.escaped = false);
    let shown = reading(&kept);
    let same = [joined(&out.source()), joined(&kept)].into_iter().find(|text| reading(text) == shown);
    same.unwrap_or_else(|| joined(&literal(&kept)))
}

/// The texts of cells as one's, showing what they do apart.
pub(super) fn together(texts: &[&str]) -> String {
    let text = texts.join(" ");
    if reading(&text) == reading(&texts.join("\n")) {
        return text;
    }
    texts.iter().map(|t| literal(t)).collect::<Vec<_>>().join(" ")
}

/// How many styles, formulas and such `text` has, and what it shows, on one
/// line. None goes on past its line.
fn reading(text: &str) -> (usize, String) {
    let (mut marks, mut shown) = (0, String::new());
    for line in text.split('\n').map(str::trim).filter(|l| !l.is_empty()) {
        let a = rinc::analyze(format!("{BEFORE}{line}"));
        let from = shown.len();
        each_inline(&a.document().blocks, &mut |i| {
            marks += usize::from(!matches!(i.kind, InlineKind::Text(_) | InlineKind::Escape(_)));
            if i.children().is_empty() {
                shown += &plain_text(std::slice::from_ref(i));
            }
        });
        // The space that is left is the one between two lines.
        shown.replace_range(from..from + BEFORE.len() - 1, "");
    }
    (marks, shown)
}

/// `text` with a `\\` before each mark in it that is of no style or link, so
/// that none becomes one's beside other text.
fn literal(text: &str) -> String {
    let line = |line: &str| {
        let a = rinc::analyze(format!("{BEFORE}{line}"));
        let mut marks = Vec::new();
        each_inline(&a.document().blocks, &mut |i| {
            if matches!(i.kind, InlineKind::Text(_)) {
                let found = a.text()[i.span.clone()].match_indices(['*', '~', '=', '^', '[', ']', '{', '}']);
                marks.extend(found.map(|(at, _)| i.span.start + at - BEFORE.len()));
            }
        });
        marks.sort_unstable();
        let mut out = line.to_owned();
        marks.iter().rev().for_each(|&at| out.insert(at, '\\'));
        out
    };
    text.split('\n').map(line).collect::<Vec<_>>().join("\n")
}

/// The cells of `rect` of the caret's table as a reader sees them, for
/// other apps: a line each row, with tabs between cells, and an HTML table.
/// Those joined to others are empty in the first.
pub fn cells_text(st: &State, rect: &Rect) -> (String, String) {
    let (mut tabs, mut html) = (String::new(), String::from("<table>"));
    let grid = table_at(st, st.selection().head).and_then(|(_, t)| t.grid());
    let rows = grid.map_or(&[][..], |g| &g.rows);
    for row in rect.rows.clone().filter(|r| *r < rows.len()) {
        html += "<tr>";
        if row > rect.rows.start {
            tabs.push('\n');
        }
        let tag = if grid.is_some_and(|g| row < g.headers) { "th" } else { "td" };
        for column in rect.columns.clone() {
            if column > rect.columns.start {
                tabs.push('\t');
            }
            let cell = &rows[row].cells[column];
            let CellPlace::Own { columns, rows } = cell.place else { continue };
            html += &format!("<{tag}");
            for (name, n) in [("colspan", columns), ("rowspan", rows)] {
                if n > 1 {
                    html += &format!(" {name}=\"{n}\"");
                }
            }
            html.push('>');
            read(st, &cell.content, &mut tabs, &mut html);
            html += &format!("</{tag}>");
        }
        html += "</tr>";
    }
    (tabs, html + "</table>")
}

/// Adds what a reader sees of `inlines` to `text`, and with its styles to
/// `html`.
fn read(st: &State, inlines: &[Inline], text: &mut String, html: &mut String) {
    let shown = st.snapshot().presentation();
    // A level at a time, without recursion: styles nest deep.
    let mut levels = vec![(inlines.iter(), "")];
    while let Some((level, tag)) = levels.last_mut() {
        let Some(i) = level.next() else {
            if !tag.is_empty() {
                *html += &format!("</{tag}>");
            }
            levels.pop();
            continue;
        };
        let tag = match &i.kind {
            InlineKind::Strong(_) => "b",
            InlineKind::Emph(_) => "i",
            InlineKind::Strike(_) => "s",
            InlineKind::Highlight(_) => "mark",
            InlineKind::Sub(_) => "sub",
            InlineKind::Sup(_) => "sup",
            InlineKind::Code { .. } => "code",
            _ => "",
        };
        if !tag.is_empty() {
            *html += &format!("<{tag}>");
        }
        if !i.children().is_empty() {
            levels.push((i.children().iter(), tag));
            continue;
        }
        let own = match &i.kind {
            InlineKind::Ref(label) => shown.numbering.targets.get(label).map(|t| t.text.clone()),
            InlineKind::Cite(_) => shown.bibliography.citations.get(&i.span.start).cloned(),
            InlineKind::FootnoteRef(id) => match shown.numbering.footnotes.get(id) {
                Some((n, _)) if *n > 0 => {
                    *text += &format!("[{n}]");
                    *html += &format!("<sup>{n}</sup>");
                    continue;
                }
                _ => Some(format!("[^{id}]")),
            },
            _ => None,
        };
        let own = one_line(&own.unwrap_or_else(|| plain_text(std::slice::from_ref(i))));
        *html += &crate::html::escape(&own);
        *text += &own;
        if !tag.is_empty() {
            *html += &format!("</{tag}>");
        }
    }
}

/// `text` with each line break and the spaces around it as one space.
fn joined(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').map(str::trim).filter(|l| !l.is_empty()).collect();
    if lines.len() < 2 { text.replace('\n', " ") } else { lines.join(" ") }
}

#[cfg(test)]
mod tests {
    use super::super::Shape;
    use super::super::random::{self, below};
    use super::super::tests::{cells as cell_span, grid, marked, session, st};
    use super::*;
    use crate::edit;
    use crate::session::Session;

    fn commit(s: &mut Session, e: Edit) {
        s.commit(e.change, e.kind).expect("an operation's edit commits");
    }

    #[test]
    fn brackets_pair_within_a_cell() {
        let typed = |before: &str, c: &str| {
            let mut s = session(before);
            let e = bracket(&s.state(), c)?;
            commit(&mut s, e);
            Some(marked(&s.state()))
        };
        let row = |cells: &str| Some(format!("@table()\n@row({cells})\n@end(table)"));
        let of = |cells: &str| format!("@table()\n@row({cells})\n@end(table)");
        // The end of a cell is as the end of a line.
        assert_eq!(typed(&of("a‸; b"), "("), row("a(‸); b"));
        assert_eq!(typed(&of("a; b‸"), "["), row("a; b[‸]"));
        assert_eq!(typed(&of(";‸"), "("), row("; (‸)"));
        assert_eq!(typed(&of("a(b‸); c"), ")"), row("a(b)‸; c"));
        assert_eq!(typed(&of("‸ab‸; c"), "*"), row("*‸ab‸*; c"));
        // The row's own bracket is no partner.
        assert_eq!(typed(&of("a; b‸"), ")"), None);
        assert_eq!(typed(&of("a‸b"), "("), None);
        assert_eq!(typed("a‸", "("), None);
    }

    #[test]
    fn a_pair_is_deleted_within_a_cell() {
        let deleted = |before: &str| {
            let mut s = session(before);
            let e = delete_pair(&s.state())?;
            commit(&mut s, e);
            Some(marked(&s.state()))
        };
        assert_eq!(deleted("@table()\n@row(a(‸))\n@end(table)"), Some("@table()\n@row(a‸)\n@end(table)".into()));
        assert_eq!(deleted("@table()\n@row(‸)\n@end(table)"), None);
        assert_eq!(deleted("(‸)"), None);
    }

    #[test]
    fn cells_copy_as_tabs_and_as_html() {
        let copied = |marked: &str, anchor: (usize, usize), head: (usize, usize)| {
            let st = st(marked);
            let rect = Shape::of(grid(&st)).rect(cell_span(anchor, head));
            cells_text(&st, &rect)
        };
        let t = "@table()\n@header(a\\;b; **b** <; <)\n@row(one\n  two; $x$; `c`)\n@row(^; ; x\\<)\n@end(table)";
        let (tabs, html) = copied(t, (0, 0), (2, 2));
        assert_eq!(tabs, "a;b\tb <\t\none two\tx\tc\n\t\tx<");
        assert_eq!(
            html,
            "<table><tr><th>a;b</th><th colspan=\"2\"><b>b</b> &lt;</th></tr>\
             <tr><td rowspan=\"2\">one two</td><td>x</td><td><code>c</code></td></tr>\
             <tr><td></td><td>x&lt;</td></tr></table>"
        );
        let (tabs, html) = copied(t, (1, 1), (1, 2));
        assert_eq!(
            (tabs.as_str(), html.as_str()),
            ("x\tc", "<table><tr><td>x</td><td><code>c</code></td></tr></table>")
        );
    }

    #[test]
    fn text_moves_between_cells_and_the_text_around() {
        let text = "One; two.\n\n@table()\n@header(a\\;b; c)\n@row(1;)\n@end(table)";
        let at = |what: &str| text.find(what).unwrap();
        let go = |from: Range<usize>, to: usize, copy: bool| {
            let mut s = session(text);
            let e = moved(&s.state(), from, to, copy)?;
            commit(&mut s, e);
            Some(marked(&s.state()))
        };
        let (one, cell, c) = (0..4, at("a\\;b")..at("; c"), at("c)"));
        // Into a cell, from the text.
        let want = text.replace("One; two", " two").replace("c)", "cOne\\;‸)");
        assert_eq!(go(one.clone(), c + 1, false), Some(want));
        let want = text.replace("1;)", "1; One\\;‸)");
        assert_eq!(go(one, at("1;)") + 2, true), Some(want));
        // Out of one, and into another before it or after.
        let want = text.replace("One", "a;b‸One").replace("a\\;b; c", "; c");
        assert_eq!(go(cell.clone(), 0, false), Some(want));
        let want = text.replace("a\\;b; c", "; a\\;b‸c");
        assert_eq!(go(cell.clone(), c, false), Some(want));
        // Not where it is no matter of cells, or it stays in one.
        assert_eq!(go(0..3, 5, false), None);
        assert_eq!(go(cell.start..cell.start + 1, cell.end, false), None);
    }

    /// Types `c` as the editor does.
    fn key(s: &mut Session, c: char) {
        let st = s.state();
        let e = put(&st, st.selection().range(), &c.to_string(), As::Typed, EditKind::Typing).expect("in a cell");
        commit(s, e);
        if let Some(e) = pair(&s.state()) {
            commit(s, e);
        }
    }

    fn row(cells: &str) -> String {
        format!("@table()\n@header(A; B; C)\n@row({cells}; Z)\n@end(table)")
    }

    /// The row's cells that [`row`] was given, now.
    fn cells(s: &Session) -> String {
        let text = marked(&s.state());
        text.strip_prefix("@table()\n@header(A; B; C)\n@row(")
            .unwrap()
            .strip_suffix("; Z)\n@end(table)")
            .unwrap()
            .to_owned()
    }

    fn typed(before: &str, keys: &str) -> String {
        let mut s = session(&row(before));
        keys.chars().for_each(|c| key(&mut s, c));
        cells(&s)
    }

    /// As [`typed`], in a row's first cell.
    fn cell(before: &str, keys: &str) -> String {
        typed(&format!("{before}; y"), keys).strip_suffix("; y").unwrap().to_owned()
    }

    #[test]
    fn typed_text_keeps_the_table() {
        for (before, keys, after) in [
            ("‸", "a;b", "a\\;b‸"),
            ("‸", "(a", "\\(a‸"),
            ("‸", "a)", "a\\)‸"),
            ("‸", "(a;b)", "(a;b)‸"),
            ("‸", "((a)", "\\((a)‸"),
            ("‸", "\\", "\\\\‸"),
            ("‸", "<", "\\<‸"),
            ("‸", "^", "\\^‸"),
            ("‸", "a<", "a<‸"),
            ("‸", "$x", "\\$x‸"),
            ("‸", "$x$", "$x$‸"),
            ("‸", "$@mat(a; b)$", "$@mat(a; b)$‸"),
            ("‸", "$\\alpha$", "$\\alpha$‸"),
            ("‸", "$5 and $6", "$5 and $6‸"),
            ("‸", "$$", "\\$\\$‸"),
            ("‸", "`a;b`", "`a;b`‸"),
            ("‸", "`a", "\\`a‸"),
            ("‸", "``", "\\`\\`‸"),
            ("‸", "@cite(k", "@cite\\(k‸"),
            ("‸", "@cite(k)", "@cite(k)‸"),
            ("‸", "[x](u;v)", "[x](u;v)‸"),
            ("‸", "<https://a;b>", "<https://a;b>‸"),
            ("‸", "a <b > c", "a <b > c‸"),
            ("[x](u \"t)‸", ";", "[x]\\(u \"t\\)\\;‸"),
            // What is there already keeps its meaning.
            ("C:\\‸dir", "(", "C:\\\\\\(‸dir"),
            ("C:\\‸dir", ";", "C:\\\\\\;‸dir"),
            ("**a‸**", ";", "**a\\;‸**"),
            ("$x‸$", "\\", "$x\\\\‸$"),
            ("$x‸$", ";", "$x;‸$"),
            ("a ‸ $x$", "$", "a \\$‸ $x$"),
            ("`a‸b`", "\\", "`a\\‸b`"),
            ("a\n‸b", "@row(1)", "a\n@row\\(1\\)‸b"),
            ("‸x‸", "y", "y‸"),
        ] {
            assert_eq!(cell(before, keys), after, "{before} + {keys}");
        }
    }

    fn deleted(before: &str, back: bool) -> Option<String> {
        let mut s = session(&row(&format!("{before}; y")));
        let e = delete_step(&s.state(), back).expect("in a cell")?;
        commit(&mut s, e);
        Some(cells(&s).strip_suffix("; y").unwrap().to_owned())
    }

    #[test]
    fn deleting_keeps_the_table() {
        for (before, after) in [
            ("a\\;‸", Some("a‸")),
            ("(a)‸", Some("\\(a‸")),
            ("a‸<", Some("‸\\<")),
            ("‸a", None),
            ("‸", None),
            ("C:\\a‸\\;", Some("C:\\\\‸\\;")),
            ("$x$‸", Some("\\$x‸")),
            ("(\\\\)‸", Some("\\(\\\\‸")),
            ("é‸", Some("‸")),
            // A line break shows as a space, and goes as one.
            ("one\n  ‸two", Some("one‸two")),
        ] {
            assert_eq!(deleted(before, true).as_deref(), after, "back from {before}");
        }
        for (before, after) in [("a‸\\;b", Some("a‸b")), ("a‸", None), ("‸", None), ("‸(a)", Some("‸a\\)"))]
        {
            assert_eq!(deleted(before, false).as_deref(), after, "forward from {before}");
        }
    }

    #[test]
    fn deleting_a_range_stays_in_the_cell() {
        let go = |before: &str, from: &str, to: &str| {
            let mut s = session(&row(before));
            let st = s.state();
            let at = |what: &str| st.text().find(what).unwrap();
            let e = delete(&st, at(from)..at(to), EditKind::Other).expect("in a cell")?;
            commit(&mut s, e);
            Some(cells(&s))
        };
        // A word's or a line's start may be cells away.
        assert_eq!(go("one; two three‸", "@row", "; Z").unwrap(), "one;‸ ");
        assert_eq!(go("one; two three‸", "three", "; Z").unwrap(), "one; two ‸");
        assert_eq!(go("one; ‸two", "one", "two"), None);
        assert_eq!(go("one;  two  ‸", "two", "; Z").unwrap(), "one;‸ ");
    }

    #[test]
    fn an_empty_cell_gets_one_space() {
        for (before, after) in [
            ("1;‸", "1; x‸"),
            ("1; ‸", "1; x‸"),
            ("1;  ‸ ", "1; x‸"),
            ("‸; 2", "x‸; 2"),
            ("  ‸; 2", "x‸; 2"),
            ("1;\n  ‸", "1;\n  x‸"),
        ] {
            assert_eq!(typed(before, "x"), after, "{before}");
        }
        // One that would change nothing that shows changes nothing.
        assert_eq!(typed("1;‸", " "), "1;‸");
        assert_eq!(typed("1; ‸two", " "), "1; ‸two");
        assert_eq!(typed("1; ‸two", "  x"), "1; x‸two");
        assert_eq!(typed("1; one‸", " two"), "1; one two‸");
    }

    #[test]
    fn a_row_over_lines_keeps_them() {
        assert_eq!(typed("1;\n  two‸\n  lines", "s;"), "1;\n  twos\\;‸\n  lines");
        assert_eq!(typed("1;\n  two\n\n  lines‸", "s"), "1;\n  two\n\n  liness‸");
    }

    /// The first cell after `text` is put over its selection.
    fn pasted(before: &str, text: &str) -> String {
        let mut s = session(&row(&format!("{before}; y")));
        let st = s.state();
        commit(&mut s, put(&st, st.selection().range(), text, As::Rin, EditKind::Other).unwrap());
        cells(&s).strip_suffix("; y").unwrap().to_owned()
    }

    #[test]
    fn commands_and_paste_go_through_the_check() {
        for (before, text, after) in [
            ("‸", "a;b\t(c", "a\\;b \\(c‸"),
            ("‸", "\\$5;", "\\$5\\;‸"),
            ("‸", "**b** $x;y$", "**b** $x;y$‸"),
            ("‸", "a\tb\r\nc;d\r\n", "a b c\\;d‸"),
            ("x‸", " two", "x two‸"),
            ("‸", "C:\\dir\\", "C:\\dir\\\\‸"),
            ("‸", "<", "\\<‸"),
            ("‸", "a\n@end(table)", "a @end(table)‸"),
        ] {
            assert_eq!(pasted(before, text), after, "{before} + {text}");
        }
        let guarded = |before: &str, f: &dyn Fn(&State) -> Edit| {
            let mut s = session(&row(&format!("{before}; y")));
            let e = guard(&s.state(), f(&s.state()));
            commit(&mut s, e);
            cells(&s).strip_suffix("; y").unwrap().to_owned()
        };
        assert_eq!(guarded("‸a\\;b‸", &|st| edit::toggle_wrap(st, "`", "`")), "`‸a;b‸`");
        assert_eq!(guarded("`‸a;b‸`", &|st| edit::toggle_wrap(st, "`", "`")), "‸a\\;b‸");
        assert_eq!(guarded("‸a\\;b‸", &|st| edit::toggle_wrap(st, "**", "**")), "**‸a\\;b‸**");
        assert_eq!(guarded("‸", &|st| edit::insert(st, ";")), "\\;‸");
        // Elsewhere a command's edit is as it was.
        let out = session("a‸\n@table()\n@header(x)\n@end(table)").state();
        assert_eq!(guard(&out, edit::insert(&out, ";")), edit::insert(&out, ";"));
    }

    #[test]
    fn what_is_pasted_over_text_is_one_line_whatever_that_is() {
        for (before, text, after) in [
            ("‸Total‸", "Total\t5\r\n", "Total 5‸"),
            ("a ‸cat‸ b", "cat\n\nhat", "a cat hat‸ b"),
            ("‸\\;‸", "a;b", "a\\;b‸"),
            ("‸", "a \r\n b \t", "a b‸"),
            ("a‸", " ", "a ‸"),
            ("‸site‸ x", "https://x.org/a\n", "[site](https://x.org/a)‸ x"),
        ] {
            let mut s = session(&row(&format!("{before}; y")));
            let e = paste(&s.state(), text).unwrap();
            commit(&mut s, e);
            assert_eq!(cells(&s), format!("{after}; y"), "{before} + {text:?}");
        }
        assert!(paste(&session("a‸").state(), "b").is_none(), "in no cell");
    }

    #[test]
    fn an_empty_pair_of_a_style_takes_text() {
        type Style = (&'static str, &'static dyn Fn(&State) -> Edit);
        let styles: [Style; 5] = [
            ("`", &|st| delete_empty_code(st).unwrap_or_else(|| guard(st, edit::toggle_wrap(st, "`", "`")))),
            ("**", &|st| guard(st, edit::toggle_wrap(st, "**", "**"))),
            ("*", &|st| guard(st, edit::toggle_wrap(st, "*", "*"))),
            ("==", &|st| guard(st, edit::toggle_wrap(st, "==", "=="))),
            ("$", &|st| guard(st, edit::toggle_wrap(st, "$", "$"))),
        ];
        for (mark, toggle) in styles {
            for (before, start, end) in [("‸; y", "", ""), ("a ‸ b; y", "a ", " b")] {
                let mut s = session(&row(before));
                let e = toggle(&s.state());
                commit(&mut s, e);
                let empty = marked(&s.state());
                "x;y".chars().for_each(|c| key(&mut s, c));
                let semicolon = if matches!(mark, "`" | "$") { ";" } else { "\\;" };
                assert_eq!(cells(&s), format!("{start}{mark}x{semicolon}y‸{mark}{end}; y"), "{empty}");
                // Emptied again, it is as it was, and off again nothing.
                for _ in 0..3 {
                    let e = delete_step(&s.state(), true).unwrap().unwrap();
                    commit(&mut s, e);
                }
                assert_eq!(marked(&s.state()), empty);
                let e = toggle(&s.state());
                commit(&mut s, e);
                assert_eq!(cells(&s), before, "{mark} off");
            }
        }
        assert_eq!(cell("‸", "``x"), "\\`\\`x‸");
    }

    #[test]
    fn a_long_paste_takes_a_moment() {
        let start = std::time::Instant::now();
        let long = "name;value (1);`code`;".repeat(1000);
        assert_eq!(pasted("‸", &long), format!("{}‸", "name\\;value (1)\\;`code`\\;".repeat(1000)));
        assert_eq!(pasted("‸", &"(".repeat(4000)), format!("{}‸", "\\(".repeat(4000)));
        assert_eq!(pasted("‸", &"[x](u ".repeat(2000)), format!("{}‸", "[x]\\(u ".repeat(2000)));
        // A parse for each character escaped would take minutes in this build.
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
    }

    #[test]
    fn the_caret_is_never_after_a_hidden_backslash() {
        let text = row("a\\;b\n  c\\\\").replace("; Z", "; `\\;`");
        let st = st(&text);
        let at = |what: &str| text.find(what).unwrap();
        assert_eq!(place(&st, at(";b")), at("\\;b"));
        assert_eq!(place(&st, at("b\n")), at("b\n"));
        assert_eq!(place(&st, at("  c") + 1), at("c\\"));
        assert_eq!(place(&st, at("c\\") + 2), at("c\\") + 1);
        let code = at("`\\;`") + 2;
        assert_eq!(place(&st, code), code, "it shows in code");
        // The spaces before a cell's text don't show, nor do an empty one's.
        let st = super::super::tests::st("@table()\n@row(  a  ;  )\n@end(table)");
        let first = "@table()\n@row(".len();
        assert_eq!([0, 1, 2, 3, 4, 5].map(|i| place(&st, first + i) - first), [2, 2, 2, 3, 4, 5]);
        assert_eq!([6, 7, 8].map(|i| place(&st, first + i) - first), [6, 6, 6]);
    }

    #[test]
    fn copied_text_means_the_same_in_a_paragraph() {
        let copy = |cell: &str| {
            copied(&st(&row(&format!("{cell}; y"))), {
                let start = row("").find("@row(").unwrap() + 5;
                start..start + cell.len()
            })
        };
        assert_eq!(copy("a\\;b \\(c \\$5"), "a;b (c \\$5");
        assert_eq!(copy("one\n   two"), "one two");
        assert_eq!(copy("\\<"), "<");
        assert_eq!(copy("[x]\\(u\\)"), "[x]\\(u\\)", "not a link");
        assert_eq!(copy("`a;b` \\*c\\*"), "`a;b` \\*c\\*");
        // A style ends on its line, so these are no style's.
        assert_eq!(copy("*a\n  b*"), "\\*a b\\*");
        assert_eq!(copy("**a** [b\n  c](u)"), "**a** \\[b c\\](u)");
        assert_eq!(copy("*a*\n  *b*"), "*a* *b*");
    }

    #[test]
    fn cells_copy_the_numbers_of_their_footnotes() {
        let st = st("@table()\n@header(A‸[^n]; B[^gone])\n@end(table)\n\n[^n]: Note");
        let (tabs, html) = cells_text(&st, &Shape::of(grid(&st)).rect(cell_span((0, 0), (0, 1))));
        assert_eq!(tabs, "A[1]\tB[^gone]");
        assert_eq!(html, "<table><tr><th>A<sup>1</sup></th><th>B[^gone]</th></tr></table>");
    }

    #[test]
    fn a_link_ends_in_its_cell_whatever_follows() {
        let followed = |next: &str, keys: &str| {
            let mut s = session(&format!("@table()\n@header(A; B)\n@row(‸{next}\n@end(table)"));
            keys.chars().for_each(|c| key(&mut s, c));
            let st = s.state();
            assert_eq!(st.analysis().diagnostics(), [], "{}", st.text());
            assert_eq!(grid(&st).rows[1].cells.len(), 2, "{}", st.text());
            st.text().lines().nth(2).unwrap().to_owned()
        };
        assert_eq!(followed(";b)", "[x](u(a))"), "@row([x](u(a));b)");
        assert_eq!(followed(";b)", "[x](u`(`)"), "@row([x]\\(u`(`\\);b)");
        assert_eq!(followed("; b\")", "[x](u \"t)"), "@row([x]\\(u \"t\\); b\")");
        assert_eq!(followed(";b>)", "a <https://c"), "@row(a \\<https://c;b>)");
    }

    #[test]
    fn an_address_that_becomes_text_keeps_its_backslashes() {
        let mut s = session(&row("[x]‸(u\\\\\\\\); y"));
        // Without its `]` it is text, in which a `\` escapes.
        let e = delete_step(&s.state(), true).unwrap().unwrap();
        commit(&mut s, e);
        assert_eq!(cells(&s), "[x‸(u\\\\\\\\\\\\\\\\); y");
    }

    #[test]
    fn undoing_a_formula_leaves_its_dollars_as_text() {
        let mut s = session(&row("‸; y"));
        "$5 and $".chars().for_each(|c| key(&mut s, c));
        assert_eq!(cells(&s), "$5 and $‸; y");
        s.undo();
        assert_eq!(cells(&s), "\\$5 and \\$‸; y");
        key(&mut s, '6');
        assert_eq!(cells(&s), "\\$5 and \\$6‸; y");
    }

    #[test]
    fn typing_a_word_is_one_undo_step() {
        let mut s = session(&row("1;‸"));
        "a;b c".chars().for_each(|c| key(&mut s, c));
        assert_eq!(cells(&s), "1; a\\;b c‸");
        s.undo();
        assert_eq!(cells(&s), "1;‸");
        s.redo();
        assert_eq!(cells(&s), "1; a\\;b c‸");
    }

    #[test]
    fn a_cell_left_open_by_hand_is_edited_as_written() {
        let mut s = session("@table()\n@header(a; b)\n@row($x‸; 2)\n@end(table)");
        key(&mut s, '$');
        assert_eq!(marked(&s.state()), "@table()\n@header(a; b)\n@row($x$‸; 2)\n@end(table)");
    }

    #[test]
    fn any_text_in_any_cell_keeps_the_table() {
        const KEYS: [char; 23] = [
            ';', '(', ')', '\\', '$', '`', '<', '^', '*', '[', ']', '{', '}', '@', '"', 'a', ' ', 'é', '~', '=', '_',
            '>', ':',
        ];
        let mut seed = 11;
        for _ in 0..3_000 {
            let mut s = session(&random::table(&mut seed));
            let start = s.state();
            let places: Vec<_> = grid(&start).cells().map(|c| c.place).collect();
            let shown: Vec<_> = (0..places.len()).filter(|&i| matches!(places[i], CellPlace::Own { .. })).collect();
            let target = shown[below(&mut seed, shown.len())];
            let others = |st: &State| {
                let cells = grid(st).cells().enumerate().filter(|(i, _)| *i != target);
                cells.map(|(_, c)| st.text()[c.extent.clone()].to_owned()).collect::<Vec<_>>()
            };
            let now = |st: &State| grid(st).cells().nth(target).unwrap().clone();
            // What the cell shows with the caret in it, a character each.
            let shows = |st: &State| Chars::of(&st.text()[now(st).span]).0;
            let (before, mut want) = (others(&start), shows(&start));
            let mut log = start.text().to_owned();
            for _ in 0..12 {
                let st = s.state();
                let at = below(&mut seed, want.len() + 1);
                let caret = now(&st).span.start + Chars(want.clone()).offset(at);
                s.set_selection(Selection::caret(caret));
                let st = s.state();
                if below(&mut seed, 4) == 0 {
                    let Some(e) = delete_step(&st, true).expect("in the cell") else { continue };
                    log += &format!("\n{at} delete");
                    commit(&mut s, e);
                } else {
                    let c = KEYS[below(&mut seed, KEYS.len())];
                    log += &format!("\n{at} {c}");
                    key(&mut s, c);
                }
                let st = s.state();
                let grid = grid(&st);
                assert_eq!(table_at(&st, 0).unwrap().0, &(0..st.text().len()), "{log}\n{}", st.text());
                assert_eq!(grid.cells().map(|c| c.place).collect::<Vec<_>>(), places, "{log}\n{}", st.text());
                assert_eq!(others(&st), before, "{log}\n{}", st.text());
                let extent = now(&st).extent;
                for d in st.analysis().diagnostics() {
                    let inside = extent.start <= d.span.start && d.span.end <= extent.end;
                    assert!(inside, "{log}\n{}\n{d:?}", st.text());
                }
                assert!(cell_at(&st, st.selection().head).is_some(), "{log}\n{}", st.text());
                assert_eq!(place(&st, st.selection().head), st.selection().head, "{log}\n{}", st.text());
                want = shows(&st);
            }
        }
    }

    #[test]
    fn a_cell_shows_what_was_typed() {
        const KEYS: [char; 14] = [';', '(', ')', '\\', '<', '^', '*', '[', ']', '@', '"', 'a', 'é', '{'];
        let mut seed = 5;
        for _ in 0..3_000 {
            let mut s = session(&row("1; ‸"));
            let mut want: Vec<char> = Vec::new();
            for _ in 0..10 {
                let cell = cell_at(&s.state(), s.state().selection().head).unwrap().1.span.clone();
                let shown = Chars::of(&s.state().text()[cell.clone()]);
                let at = below(&mut seed, want.len() + 1);
                if !want.is_empty() {
                    s.set_selection(Selection::caret(cell.start + shown.offset(at)));
                }
                if below(&mut seed, 4) == 0 {
                    let e = delete_step(&s.state(), true).expect("in the cell");
                    assert_eq!(e.is_some(), at > 0);
                    if let Some(e) = e {
                        commit(&mut s, e);
                        want.remove(at - 1);
                    }
                } else {
                    let c = KEYS[below(&mut seed, KEYS.len())];
                    key(&mut s, c);
                    want.insert(at, c);
                }
                let st = s.state();
                let cell = cell_at(&st, st.selection().head).unwrap().1;
                let shown: String = Chars::of(&st.text()[cell.span.clone()]).0.iter().map(|c| c.c).collect();
                assert_eq!(shown, want.iter().collect::<String>(), "{}", st.text());
            }
        }
    }
}
