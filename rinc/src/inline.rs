//! Inline parsing: emphasis, code, math, color, links, commands
//! (`@ref(label)`, `@cite(source)`), footnote references, escapes and line
//! breaks.
//!
//! Every inline has exactly one way to be written, and nothing becomes markup
//! by guesswork: what isn't written as markup is text.
//!
//! Text is read a line at a time, on the source itself, so spans need no
//! mapping: every inline scope ends on its line. Code, math and commands
//! are eager: their opener opens them, and when nothing closes them on the
//! line they take the rest of it, read as their source. Styles, colors and
//! brackets are paired once the line is read; those left unpaired are text.

use crate::ast::{Arg, Cell, CellPlace, Cited, Inline, InlineKind, Label, Span, Value, ValueKind, plain_text};
use crate::color::Color;
use crate::commands::{Command, Place, Syntax};
use crate::scope::{Out, ScopeKind};
use crate::{Diagnostic, MAX_NESTING};

/// A line of text, read.
pub(crate) struct Read {
    pub inlines: Vec<Inline>,
    /// The label ending it, where one may: its name and its `{#name}`.
    pub label: Option<(String, Span)>,
    /// Where the `\` ending it is, when it breaks the line.
    pub hard_break: Option<usize>,
}

/// How a line of text is read.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Opts {
    /// A `{#label}` may end it.
    pub label: bool,
    /// Another line of its paragraph follows, so a `\` ending it breaks
    /// the line.
    pub breaks: bool,
}

/// The text `span` of `src`: one line's, without the spaces ending it.
pub(crate) fn line(src: &str, span: Span, opts: Opts, out: &mut Out) -> Read {
    let mut p = Parser::new(src, span, false, out);
    p.breaks = opts.breaks;
    if opts.label {
        p.label_at = src[p.lo..p.end].rfind("{#").map(|k| p.lo + k);
    }
    p.run();
    let inlines = p.finish();
    Read { inlines, label: p.label, hard_break: p.hard_break }
}

/// The text of a paragraph's lines, each given as its text's span (without
/// the spaces ending it) and the end of its line, where its `\n` is.
pub(crate) fn lines(src: &str, lines: &[(Span, usize)], out: &mut Out) -> Vec<Inline> {
    let mut inlines = Vec::new();
    for (k, (text, line_end)) in lines.iter().enumerate() {
        let last = k + 1 == lines.len();
        let read = line(src, text.clone(), Opts { label: false, breaks: !last }, out);
        inlines.extend(read.inlines);
        if !last {
            let (kind, start) = match read.hard_break {
                Some(at) => (InlineKind::HardBreak, at),
                None => (InlineKind::SoftBreak, text.end),
            };
            inlines.push(Inline { kind, span: start..line_end + 1 });
        }
    }
    inlines
}

/// The Rin text in an `@name(…)`.
pub(crate) struct Enclosed {
    pub inlines: Vec<Inline>,
    /// Where the `)` closing it is, if one does.
    pub close: Option<usize>,
    /// Whether its text holds a `(`, which needs a `)` of its own.
    pub has_parens: bool,
}

/// The Rin text of a `@format(…)` whose `(` is at `open` of `src`, to the
/// `)` closing it, or `end`, the end of its line.
pub(crate) fn format(src: &str, open: usize, end: usize, out: &mut Out) -> Enclosed {
    enclosed(src, open, end, true, out)
}

/// The Rin text of a `@title(…)` whose `(` is at `open` of `src`, read as
/// any text is, to the `)` closing it, or `end`, the end of its line.
pub(crate) fn title(src: &str, open: usize, end: usize, out: &mut Out) -> Enclosed {
    enclosed(src, open, end, false, out)
}

/// The Rin text in the `(…)` whose `(` is at `open` of `src`, to the `)`
/// closing it, or `end`; a `@format(…)`'s when `formatted`.
fn enclosed(src: &str, open: usize, end: usize, formatted: bool, out: &mut Out) -> Enclosed {
    let mut p = Parser::new(src, open + 1..end, formatted, out);
    p.close_paren = true;
    let close = p.run();
    let inlines = p.finish();
    Enclosed { inlines, close, has_parens: p.has_parens }
}

/// What to do about an `@name(` left open, whose text holds a `(` when
/// `has_parens`: that one may have taken its `)`.
pub(crate) fn closing_help(has_parens: bool) -> &'static str {
    if has_parens {
        "end it with `)`; a `(` in its text needs a `)` of its own, or is written `\\(`"
    } else {
        "end it with `)`"
    }
}

/// The cells of a table's row, read a line at a time from after its `(`,
/// split at each `;` outside parentheses, code, math, addresses and
/// commands. A line break between them or in one is a space.
#[derive(Default)]
pub(crate) struct Cells {
    /// Those a `;` has ended.
    ended: Vec<Cell>,
    /// Where the one being read starts, and what it holds so far.
    start: usize,
    inlines: Vec<Inline>,
    /// Where the last line with text ended, once one has.
    line_end: Option<usize>,
    /// How many `(` of the text await their `)`, and whether it holds any.
    open_parens: usize,
    pub has_parens: bool,
}

impl Cells {
    /// Those from `start`.
    pub fn from(start: usize) -> Cells {
        Cells { start, ..Cells::default() }
    }

    /// Reads the text of `line` of `src`, a line or what is left of it;
    /// returns where the `)` that ends the row is, if it is on it.
    pub fn line(&mut self, src: &str, line: Span, out: &mut Out) -> Option<usize> {
        let text = trimmed(src, line);
        if text.is_empty() {
            return None;
        }
        if let Some(end) = self.line_end.replace(text.end) {
            self.inlines.push(Inline { kind: InlineKind::SoftBreak, span: end..text.start });
        }
        let mut p = Parser::new(src, text, false, out);
        p.close_paren = true;
        p.open_parens = self.open_parens;
        p.cells = Some(std::mem::take(self));
        let close = p.run();
        let rest = p.finish();
        let (open_parens, has_parens) = (p.open_parens, p.has_parens);
        *self = p.cells.take().expect("the row's cells");
        self.inlines.extend(rest);
        self.open_parens = open_parens;
        self.has_parens |= has_parens;
        close
    }

    /// Ends the cell being read at `at`, where a `;` or the row's end is.
    fn separate(&mut self, src: &str, at: usize) {
        let extent = self.start..at;
        let (span, mut content) = (trimmed(src, extent.clone()), std::mem::take(&mut self.inlines));
        // The spaces and line breaks around its text are no part of it.
        content.retain(|i| i.span.start < span.end && i.span.end > span.start);
        if let Some(Inline { kind: InlineKind::Text(t), span }) = content.first_mut() {
            let n = t.len() - t.trim_start().len();
            t.drain(..n);
            span.start += n;
        }
        if let Some(Inline { kind: InlineKind::Text(t), span }) = content.last_mut() {
            let n = t.len() - t.trim_end().len();
            t.truncate(t.len() - n);
            span.end -= n;
        }
        self.ended.push(Cell { extent, span, content, place: CellPlace::ONE });
        self.start = at + 1;
    }

    /// All of them, the row ending at `at`.
    pub fn end(mut self, src: &str, at: usize) -> Vec<Cell> {
        self.separate(src, at);
        self.ended
    }
}

/// `span` of `src` without the spaces around it; where it starts if there
/// is nothing else.
fn trimmed(src: &str, span: Span) -> Span {
    let text = &src[span.clone()];
    let start = span.start + text.len() - text.trim_start().len();
    if start == span.end { span.start..span.start } else { start..start + text.trim().len() }
}

/// Whether `c` may be part of a label, after `{#`, `@` or `[^`.
pub fn is_label_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || b"_-:.".contains(&c)
}

/// An address or title as written, its backslash escapes read.
pub fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match chars.peek() {
            Some(&n) if c == '\\' && n.is_ascii_punctuation() => {
                out.push(n);
                chars.next();
            }
            _ => out.push(c),
        }
    }
    out
}

/// A label in braces, `{#label}`, at `i` of `v`: the label, and where
/// the braces end.
pub(crate) fn braced_label(v: &str, i: usize) -> Option<(String, usize)> {
    let rest = v.get(i..)?.strip_prefix('{')?;
    let end = rest.find(['}', '\n']).filter(|&e| rest.as_bytes()[e] == b'}')?;
    let label = rest[..end].strip_prefix('#')?;
    (!label.is_empty() && label.bytes().all(is_label_byte)).then(|| (label.to_owned(), i + end + 2))
}

/// Reads each style nested more than [`MAX_NESTING`] deep as text: its
/// markers become text, and what it holds is kept, a level up. The styles
/// are built from the inside out, so how deep each sits is only known once
/// all are built. Returns the spans of the styles read as text.
fn too_deep_as_text(inlines: &mut Vec<Inline>, v: &str, diagnostics: &mut Vec<Diagnostic>) -> Vec<Span> {
    let mut flat = Vec::new();
    let mut levels = vec![(inlines, 1)];
    while let Some((level, depth)) = levels.pop() {
        if depth > MAX_NESTING && level.iter_mut().any(|i| children(i).is_some()) {
            let all = std::mem::take(level).into_iter().flat_map(|i| unstyled(i, v, diagnostics, &mut flat));
            *level = joined(all.collect());
            continue;
        }
        levels.extend(level.iter_mut().filter_map(children).map(|c| (c, depth + 1)));
    }
    flat
}

/// `i` without the styles it is and holds, their markers as text; an
/// error if it is a style. A level at a time, as they may nest thousands
/// deep. Each style's span goes to `flat`.
fn unstyled(i: Inline, v: &str, diagnostics: &mut Vec<Diagnostic>, flat: &mut Vec<Span>) -> Vec<Inline> {
    enum Left {
        Inline(Inline),
        Marker(Span),
    }
    let mut out = Vec::new();
    let mut left = vec![Left::Inline(i)];
    let mut first = true;
    while let Some(next) = left.pop() {
        let mut i = match next {
            Left::Inline(i) => i,
            Left::Marker(span) => {
                if !span.is_empty() {
                    out.push(Inline { kind: InlineKind::Text(v[span.clone()].to_owned()), span });
                }
                continue;
            }
        };
        let span = i.span.clone();
        let Some(c) = children(&mut i) else {
            out.push(i);
            continue;
        };
        let held = std::mem::take(c);
        if std::mem::take(&mut first) {
            let message = format!("styles, colors and links nest at most {MAX_NESTING} deep");
            let d = Diagnostic::error(span.clone(), message).help("what nests deeper is read as text");
            diagnostics.push(d);
        }
        flat.push(span.clone());
        let open = held.first().map_or(span.end, |h| h.span.start);
        let close = held.last().map_or(span.end, |h| h.span.end);
        left.push(Left::Marker(close..span.end));
        left.extend(held.into_iter().rev().map(Left::Inline));
        left.push(Left::Marker(span.start..open));
    }
    out
}

/// `inlines` with text next to text made one.
fn joined(inlines: Vec<Inline>) -> Vec<Inline> {
    let mut out: Vec<Inline> = Vec::with_capacity(inlines.len());
    for i in inlines {
        match (out.last_mut(), &i.kind) {
            (Some(Inline { kind: InlineKind::Text(t), span }), InlineKind::Text(more)) if span.end == i.span.start => {
                t.push_str(more);
                span.end = i.span.end;
            }
            _ => out.push(i),
        }
    }
    out
}

/// What a style holds, if `i` is one.
fn children(i: &mut Inline) -> Option<&mut Vec<Inline>> {
    match &mut i.kind {
        InlineKind::Emph(c)
        | InlineKind::Strong(c)
        | InlineKind::Strike(c)
        | InlineKind::Highlight(c)
        | InlineKind::Sub(c)
        | InlineKind::Sup(c)
        | InlineKind::Color { children: c, .. }
        | InlineKind::Link { children: c, .. } => Some(c),
        _ => None,
    }
}

/// A run of `*`, `~`, `=` or `^` that may open or close a style.
#[derive(Debug)]
struct Delim {
    ch: u8,
    start: usize,
    /// What is left of it unmatched.
    len: usize,
    /// Text follows it: it may open.
    can_open: bool,
    /// Text comes before it: it may close.
    can_close: bool,
}

#[derive(Debug)]
enum Tok {
    Node(Inline),
    Text(Span),
    Delim(Delim),
    ColorOpen { span: Span, color: Color, background: bool },
    BracketOpen { span: Span },
}

struct Parser<'a, 'o> {
    /// The source up to the end of the text read: nothing past it is seen.
    v: &'a str,
    /// The whole source, and the end of the text's line, where the spaces
    /// ending it end: a scope left open runs there.
    src: &'a str,
    line_end: usize,
    /// Where the text read starts and ends in `v`.
    lo: usize,
    end: usize,
    toks: Vec<Tok>,
    /// Where each `BracketOpen` is in `toks`, innermost last: a `]` finds
    /// its opener without a search.
    brackets: Vec<usize>,
    /// How many of `brackets`, from the bottom, a link has closed over:
    /// links hold no links, so these open none.
    closed_over: usize,
    /// Where each `ColorOpen` is in `toks`, innermost last.
    colors: Vec<usize>,
    out: &'o mut Out,
    /// How many scopes `out` held when the inlines being read began.
    scopes_from: usize,
    /// Whether the text is a `@format(…)`'s.
    formatted: bool,
    /// Whether a `)` ends the text: a `@format(…)`'s, a `@title(…)`'s or a
    /// row's.
    close_paren: bool,
    /// How many `(` of the text await their `)`, when one ends it, and
    /// whether it holds any.
    open_parens: usize,
    has_parens: bool,
    /// Whether a `\` ending the text breaks the line.
    breaks: bool,
    hard_break: Option<usize>,
    /// The last `{#` of the text, when a label may end it.
    label_at: Option<usize>,
    label: Option<(String, Span)>,
    /// A table row's cells so far, when the text is a row's.
    cells: Option<Cells>,
    /// The parentheses last paired, for destinations.
    parens: Parens,
}

/// Bytes that may start something other than text.
const SPECIAL: &[u8] = b"\\`$*~=^{[]@<;()";

impl<'a, 'o> Parser<'a, 'o> {
    fn new(src: &'a str, span: Span, formatted: bool, out: &'o mut Out) -> Self {
        let scopes_from = out.scopes.len();
        let line_end = src[span.end..].find('\n').map_or(src.len(), |e| span.end + e);
        Parser {
            v: &src[..span.end],
            src,
            line_end,
            lo: span.start,
            end: span.end,
            toks: Vec::new(),
            brackets: Vec::new(),
            closed_over: 0,
            colors: Vec::new(),
            out,
            scopes_from,
            formatted,
            close_paren: false,
            open_parens: 0,
            has_parens: false,
            breaks: false,
            hard_break: None,
            label_at: None,
            label: None,
            cells: None,
            parens: Parens::default(),
        }
    }

    /// Reads the text, to its end or the `)` that ends it, the first that
    /// closes no `(` of the text, and returns where that `)` is.
    fn run(&mut self) -> Option<usize> {
        let b = self.v.as_bytes();
        let mut i = self.lo;
        while i < self.end {
            i = match b[i] {
                b'\\' => self.backslash(i),
                b'`' => self.code(i),
                b'$' => self.math(i),
                b'*' | b'~' | b'=' | b'^' => self.delim(i),
                b'{' => self.brace(i),
                b'[' => self.open_bracket(i),
                b']' => self.close_bracket(i),
                b'@' => self.command(i),
                b'<' => self.autolink(i),
                // Of a row, outside its parentheses.
                b';' if self.open_parens == 0 && self.cells.is_some() => {
                    let inlines = self.finish();
                    if let Some(cells) = &mut self.cells {
                        cells.inlines.extend(inlines);
                        cells.separate(self.src, i);
                    }
                    i + 1
                }
                b'(' if self.close_paren => {
                    self.open_parens += 1;
                    self.has_parens = true;
                    self.text(i..i + 1);
                    i + 1
                }
                b')' if self.close_paren => {
                    if self.open_parens == 0 {
                        return Some(i);
                    }
                    self.open_parens -= 1;
                    self.text(i..i + 1);
                    i + 1
                }
                _ => {
                    let end =
                        b[i + 1..self.end].iter().position(|c| SPECIAL.contains(c)).map_or(self.end, |p| i + 1 + p);
                    self.text(i..end);
                    end
                }
            };
        }
        None
    }

    /// The inlines read since the last cell, styles paired.
    fn finish(&mut self) -> Vec<Inline> {
        let mut toks = std::mem::take(&mut self.toks);
        emphasis(&mut toks, 0, self.v, self.out);
        let mut inlines = to_inlines(toks, self.v);
        let flat = too_deep_as_text(&mut inlines, self.v, &mut self.out.diagnostics);
        if !flat.is_empty() {
            self.forget_scopes_of(&flat);
        }
        self.brackets.clear();
        self.colors.clear();
        self.closed_over = 0;
        self.scopes_from = self.out.scopes.len();
        inlines
    }

    /// Forgets the scopes of the styles, colors and links at `flat`, read
    /// as text: their own, not what they hold. Only this read's scopes are
    /// looked at.
    fn forget_scopes_of(&mut self, flat: &[Span]) {
        let starts: std::collections::HashSet<usize> = flat.iter().map(|s| s.start).collect();
        let ends: std::collections::HashSet<usize> = flat.iter().map(|s| s.end).collect();
        let styled = |k: ScopeKind| {
            use ScopeKind::*;
            matches!(k, Emphasis | Strong | Strike | Highlight | Subscript | Superscript | Color | LinkText | Autolink)
        };
        let recorded = &mut self.out.scopes;
        // A link's destination ends where the link does, and holds its title.
        // Destinations don't overlap: ordered, the one that may hold a scope
        // is the last starting at or before it.
        let mut destinations: Vec<Span> = recorded[self.scopes_from..]
            .iter()
            .filter(|s| s.kind == ScopeKind::Destination && ends.contains(&s.end()))
            .map(|s| s.open.start..s.end())
            .collect();
        destinations.sort_by_key(|d| d.start);
        let in_destination = |s: &crate::scope::Scope| {
            let k = destinations.partition_point(|d| d.start <= s.open.start);
            k > 0 && s.end() <= destinations[k - 1].end
        };
        let mut read = recorded.split_off(self.scopes_from);
        read.retain(|s| !((styled(s.kind) && starts.contains(&s.open.start)) || in_destination(s)));
        recorded.append(&mut read);
    }

    /// Whether a link's text is open here: links hold no links.
    fn in_link(&self) -> bool {
        self.brackets.len() > self.closed_over
    }

    /// Opens a link's text.
    fn open(&mut self, span: Span) {
        self.brackets.push(self.toks.len());
        self.toks.push(Tok::BracketOpen { span });
    }

    /// Forgets the innermost `BracketOpen`, left in `toks`: where it is,
    /// and whether it may still open a link.
    fn forget_bracket(&mut self) -> Option<(usize, bool)> {
        let o = self.brackets.pop()?;
        let active = self.brackets.len() >= self.closed_over;
        self.closed_over = self.closed_over.min(self.brackets.len());
        Some((o, active))
    }

    fn text(&mut self, span: Span) {
        match self.toks.last_mut() {
            Some(Tok::Text(prev)) if prev.end == span.start => prev.end = span.end,
            _ => self.toks.push(Tok::Text(span)),
        }
    }

    fn node(&mut self, kind: InlineKind, span: Span) {
        self.toks.push(Tok::Node(Inline { kind, span }));
    }

    /// An inline scope opened at `open` that nothing closes on its line:
    /// what it holds isn't checked; it is an error, read as its source.
    fn unclosed(&mut self, kind: ScopeKind, open: Span, mark: crate::scope::Mark, error: Diagnostic) -> usize {
        self.out.forget_diagnostics(mark);
        self.out.scope(kind, open.clone(), open.end..self.line_end, None);
        self.out.report(error);
        self.text(open.start..self.end);
        self.end
    }

    /// `\` ending a line that goes on, a hard break; before punctuation,
    /// that character.
    fn backslash(&mut self, i: usize) -> usize {
        match self.v[i + 1..].chars().next() {
            None if self.breaks => {
                self.hard_break = Some(i);
                return i + 1;
            }
            Some(c) if c.is_ascii_punctuation() => self.node(InlineKind::Escape(c), i..i + 2),
            _ => {
                self.text(i..i + 1);
                return i + 1;
            }
        }
        i + 2
    }

    /// `` `code` ``, between runs of as many backticks; what is between
    /// them is the code, as it is.
    fn code(&mut self, i: usize) -> usize {
        let b = self.v.as_bytes();
        let n = run_len(b, i, b'`');
        let mut j = i + n;
        while j < self.end {
            if b[j] != b'`' {
                j += 1;
                continue;
            }
            let m = run_len(b, j, b'`');
            if m == n {
                let content = i + n..j;
                self.out.scope(ScopeKind::Code, i..i + n, content.clone(), Some(j..j + n));
                let code = self.v[content.clone()].to_owned();
                self.node(InlineKind::Code { code, content }, i..j + n);
                return j + n;
            }
            j += m;
        }
        let ticks = "`".repeat(n);
        let d = Diagnostic::error(i..i + n, "this code isn't closed on its line")
            .help(format!("close it with `{ticks}`, or write `\\`` for each backtick"));
        let mark = self.out.mark();
        self.unclosed(ScopeKind::Code, i..i + n, mark, d)
    }

    /// `$math$` on one line, to the next `$` outside its text; `\$` is a
    /// dollar, and `$$`, which holds no formula, is text.
    fn math(&mut self, i: usize) -> usize {
        let b = self.v.as_bytes();
        if b.get(i + 1) == Some(&b'$') {
            let d = Diagnostic::error(i..i + 2, "`$$` holds no formula")
                .help("write `\\$` for each dollar sign, or display math between `@math()` and `@end(math)` lines");
            self.out.report(d);
            self.text(i..i + 2);
            return i + 2;
        }
        let Some(j) = crate::math::inline_close(b, i + 1, self.end) else {
            let mark = self.out.mark();
            crate::math::read_scopes(self.src, i + 1..self.line_end, self.out);
            let d = Diagnostic::error(i..i + 1, "this `$` opens a formula that isn't closed on its line")
                .help("close it with `$`, or write `\\$` for a dollar sign");
            return self.unclosed(ScopeKind::Math, i..i + 1, mark, d);
        };
        let content = i + 1..j;
        self.out.scope(ScopeKind::Math, i..i + 1, content.clone(), Some(j..j + 1));
        let formula = crate::math::read(self.v, content.clone(), crate::math::Mode::Inline, self.out);
        for d in &formula.diagnostics {
            let span = d.span.start + content.start..d.span.end + content.start;
            self.out.report(Diagnostic { span, ..d.clone() });
        }
        let math = self.v[content.clone()].to_owned();
        self.node(InlineKind::Math { math, content, formula: Box::new(formula) }, i..j + 1);
        j + 1
    }

    /// `*`, `**` or `***`; `~~` or `~`; `==`; `^`. It opens before text and
    /// closes after it.
    fn delim(&mut self, i: usize) -> usize {
        let b = self.v.as_bytes();
        let ch = b[i];
        let n = run_len(b, i, ch);
        let fits = match ch {
            b'*' => n <= 3,
            b'~' => n <= 2,
            b'=' => n == 2,
            _ => n == 1,
        };
        if !fits {
            self.text(i..i + n);
            return i + n;
        }
        let can_open = self.v[i + n..].chars().next().is_some_and(|c| !c.is_whitespace());
        let can_close = self.v[self.lo..i].chars().next_back().is_some_and(|c| !c.is_whitespace());
        self.toks.push(Tok::Delim(Delim { ch, start: i, len: n, can_open, can_close }));
        i + n
    }

    /// The label ending the text, `{#label}`; `{color}`, `{bg:color}` and
    /// `{/}`; text when it is none of them.
    fn brace(&mut self, i: usize) -> usize {
        let rest = &self.v[i + 1..];
        if self.label_at == Some(i) && rest.find('}') == Some(rest.len() - 1) {
            return self.label(i);
        }
        if let Some(p) = rest.find(['}', '{']).filter(|&p| rest.as_bytes()[p] == b'}' && p <= 64) {
            let inner = &rest[..p];
            let end = i + p + 2;
            if inner == "/" {
                if self.close_color(end) {
                    return end;
                }
            } else {
                let (background, spec) = inner.strip_prefix("bg:").map_or((false, inner), |s| (true, s));
                if let Some(color) = Color::parse(spec) {
                    self.colors.push(self.toks.len());
                    self.toks.push(Tok::ColorOpen { span: i..end, color, background });
                    return end;
                }
            }
        }
        self.text(i..i + 1);
        i + 1
    }

    /// The `{#…}` at `i`, ending the text where a label may: the label, or
    /// an error and text if it isn't one.
    fn label(&mut self, i: usize) -> usize {
        match braced_label(self.v, i) {
            Some((id, end)) if end == self.end => {
                self.out.labels.push(Label { name: id.clone(), span: i..end });
                self.label = Some((id, i..end));
                // The text before it ends where its words do.
                if let Some(Tok::Text(span)) = self.toks.last_mut() {
                    span.end = span.start + self.v[span.clone()].trim_end().len();
                    if span.start == span.end {
                        self.toks.pop();
                    }
                }
            }
            _ => {
                let d = Diagnostic::error(i..self.end, format!("`{}` isn't a label", &self.v[i..self.end]))
                    .help("a label is `{#name}`, the name letters, digits, `-`, `_`, `:` and `.`");
                self.out.report(d);
                self.text(i..self.end);
            }
        }
        self.end
    }

    /// Closes the innermost open color at `end`, if there is one.
    fn close_color(&mut self, end: usize) -> bool {
        let Some(o) = self.colors.pop() else { return false };
        // The brackets it holds are left as text.
        while self.brackets.last().is_some_and(|&b| b > o) {
            self.forget_bracket();
        }
        emphasis(&mut self.toks, o + 1, self.v, self.out);
        let children = to_inlines(self.toks.drain(o + 1..).collect(), self.v);
        let Some(Tok::ColorOpen { span, color, background }) = self.toks.pop() else { unreachable!() };
        self.out.scope(ScopeKind::Color, span.clone(), span.end..end - 3, Some(end - 3..end));
        self.node(InlineKind::Color { color, background, children }, span.start..end);
        true
    }

    /// `[^id]`, a footnote reference; else `[` that may open a link.
    fn open_bracket(&mut self, i: usize) -> usize {
        let b = self.v.as_bytes();
        if b.get(i + 1) == Some(&b'^') {
            let len = b[i + 2..].iter().take_while(|&&c| is_label_byte(c)).count();
            if len > 0 && b.get(i + 2 + len) == Some(&b']') {
                self.node(InlineKind::FootnoteRef(self.v[i + 2..i + 2 + len].to_owned()), i..i + 3 + len);
                return i + 3 + len;
            }
        }
        self.open(i..i + 1);
        i + 1
    }

    /// `]` closing a link, if `(url)` follows; else text.
    fn close_bracket(&mut self, i: usize) -> usize {
        let Some((o, active)) = self.forget_bracket() else {
            self.text(i..i + 1);
            return i + 1;
        };
        let Tok::BracketOpen { span: open, .. } = &self.toks[o] else { unreachable!() };
        let open = open.clone();
        // A link here can't be, as one holds it; Markdown's image is told.
        let image = self.markdown_image(o, open.start);
        if !active && image.is_none() {
            return self.unpaired(o, open, i..i + 1);
        }
        let Some(dest) = self.destination(i + 1) else {
            return self.unpaired(o, open, i..i + 1);
        };
        if let Some(bang) = image.filter(|_| !active) {
            self.markdown_image_error(bang..dest.end, &dest.url, "");
            return self.unpaired(o, open, i..dest.end);
        }
        let end = dest.end;
        self.out.scope(ScopeKind::LinkText, open.clone(), open.end..i, Some(i..i + 1));
        self.out.scope(ScopeKind::Destination, i + 1..i + 2, i + 2..end - 1, Some(end - 1..end));
        if let Some(t) = dest.title_span {
            self.out.scope(ScopeKind::String, t.start..t.start + 1, t.start + 1..t.end - 1, Some(t.end - 1..t.end));
        }
        // Colors left open in its text are text.
        while self.colors.last().is_some_and(|&c| c > o) {
            self.colors.pop();
        }
        emphasis(&mut self.toks, o + 1, self.v, self.out);
        let children = to_inlines(self.toks.drain(o + 1..).collect(), self.v);
        self.toks.pop();
        if let Some(bang) = image {
            self.markdown_image_error(bang..end, &dest.url, &plain_text(&children));
        }
        self.closed_over = self.brackets.len();
        self.node(InlineKind::Link { url: dest.url, title: dest.title, children }, open.start..end);
        end
    }

    /// The `[` at `open`, `toks[o]`, and `close`, from its `]`, that make
    /// no link: text.
    fn unpaired(&mut self, o: usize, open: Span, close: Span) -> usize {
        self.toks[o] = Tok::Text(open);
        let end = close.end;
        self.text(close);
        end
    }

    /// The error Markdown's image `at` gets, of `url`, its text `caption`:
    /// how Rin writes it.
    fn markdown_image_error(&mut self, at: Span, url: &str, caption: &str) {
        let call = match caption.trim() {
            "" => format!("@img({})", crate::args::quoted(url)),
            c => format!("@img({}, caption={})", crate::args::quoted(url), crate::args::quoted(c)),
        };
        self.out.report(
            Diagnostic::error(at, "Rin writes an image as `@img(…)`, on a line of its own")
                .help(format!("write `{call}`; `\\!` writes an exclamation mark before a link")),
        );
    }

    /// Where the `!` is that makes the link whose `[` is `toks[o]`, at
    /// `open`, Markdown's image: one written as text right before it, where
    /// a word starts.
    fn markdown_image(&self, o: usize, open: usize) -> Option<usize> {
        let bang = open.checked_sub(1).filter(|&b| b >= self.lo && self.v.as_bytes()[b] == b'!')?;
        let written = o.checked_sub(1).is_some_and(|t| matches!(&self.toks[t], Tok::Text(s) if s.end == open));
        let starts_word = self.v[self.lo..bang].chars().next_back().is_none_or(|c| !c.is_alphanumeric() && c != '_');
        (written && starts_word).then_some(bang)
    }

    /// `(url)` or `(url "title")` at `i`, whole on its line: the address
    /// has no spaces, and ends at the `)` that closes the `(` before it,
    /// each `(` in it needing its own (`\(` and `\)` write one); the title
    /// is a string.
    fn destination(&mut self, i: usize) -> Option<Destination> {
        let b = self.v.as_bytes();
        if b.get(i) != Some(&b'(') {
            return None;
        }
        if !self.parens.span.contains(&i) {
            self.parens = Parens::read(b, i);
        }
        let url = |end: usize| unescape(&self.v[i + 1..end]);
        if let Some(&close) = self.parens.close.get(&i) {
            return Some(Destination { url: url(close), title: None, title_span: None, end: close + 1 });
        }
        // A space ends the address, so only its last `(` left open can be
        // this one, which the `)` after a title closes.
        let stop = self.parens.span.end;
        if self.parens.left_open != Some(i) || b.get(stop) != Some(&b' ') {
            return None;
        }
        let q = stop + b[stop..].iter().take_while(|&&c| c == b' ').count();
        if b.get(q) != Some(&b'"') {
            return None;
        }
        let mut k = q + 1;
        while *b.get(k)? != b'"' {
            k += if b[k] == b'\\' { 2 } else { 1 };
        }
        (b.get(k + 1) == Some(&b')')).then(|| Destination {
            url: url(stop),
            title: Some(unescape(&self.v[q + 1..k])),
            title_span: Some(q..k + 1),
            end: k + 2,
        })
    }

    /// `@name(…)`, a command, where a word starts: `me@example.org` is
    /// text, and so is an `@` before anything but a letter.
    fn command(&mut self, i: usize) -> usize {
        let b = self.v.as_bytes();
        let starts_word = self.v[self.lo..i].chars().next_back().is_none_or(|c| !c.is_alphanumeric() && c != '_');
        if !starts_word || !b.get(i + 1).is_some_and(u8::is_ascii_alphabetic) {
            self.text(i..i + 1);
            return i + 1;
        }
        let open = i + 1 + b[i + 1..].iter().take_while(|c| c.is_ascii_alphanumeric()).count();
        let name = &self.v[i + 1..open];
        // Commands of a source's fields are no commands in text.
        let command = crate::commands::command(name).filter(|c| c.place != Place::Field);
        let error = match (command, b.get(open)) {
            (Some(c), Some(b'(')) if c.place == Place::Text && c.syntax == Syntax::Label => {
                return self.reference(i, open);
            }
            (Some(c), Some(b'(')) if c.place == Place::Text && c.syntax == Syntax::Citations => {
                return self.citation(i, open);
            }
            (Some(c), _) if c.place == Place::Text => {
                Diagnostic::error(i..open, format!("`@{name}` is written `{}`", c.usage))
            }
            (Some(c @ Command { place: Place::Body(block), .. }), _) => {
                Diagnostic::error(i..open, format!("`@{name}(…)` goes in a {block}")).help(c.placement)
            }
            (Some(c), _) => {
                let written = if c.syntax == Syntax::Nothing { "()" } else { "(…)" };
                Diagnostic::error(i..open, format!("`@{name}{written}` is a block of its own")).help(c.placement)
            }
            (None, Some(b'(')) => Diagnostic::error(i..open, format!("there is no command `@{name}`"))
                .help(format!("text holds {}; write `\\@` for an at sign", crate::commands::in_text())),
            _ => {
                // All of what reads as a label, for the help.
                let mut len = b[i + 1..].iter().take_while(|&&c| is_label_byte(c)).count();
                while !b[i + len].is_ascii_alphanumeric() {
                    len -= 1;
                }
                let label = &self.v[i + 1..i + 1 + len];
                self.out.report(
                    Diagnostic::error(i..i + 1 + len, format!("`@{label}` isn't a command"))
                        .help(format!("refer to a label with `@ref({label})`; write `\\@` for an at sign")),
                );
                self.text(i..i + 1 + len);
                return i + 1 + len;
            }
        };
        self.out.report(error);
        self.text(i..open);
        open
    }

    /// `@cite(…)`, from `i`, its `(` at `open`: sources separated by `;`,
    /// each with its `key=value`s after a `,`.
    fn citation(&mut self, i: usize, open: usize) -> usize {
        let mark = self.out.mark();
        // In a `@format(…)`'s text, what it adds is read as already nested as
        // deep as allowed, so it holds no `@format(…)`: text and arguments
        // don't nest in turn.
        let depth = if self.formatted { MAX_NESTING } else { 0 };
        let parsed = crate::args::read(&self.src[..self.line_end], open, true, depth, self.out);
        let Some(end) = parsed.end else {
            let d = Diagnostic::error(i..open + 1, "`@cite(` isn't closed").help(closing_help(parsed.has_parens));
            return self.unclosed(ScopeKind::Citation, i..open + 1, mark, d);
        };
        self.out.scope(ScopeKind::Citation, i..open + 1, open + 1..end - 1, Some(end - 1..end));
        let mut cited = Vec::new();
        for group in parsed.groups {
            let span = group.first().map_or(open, |a| a.span.start)..group.last().map_or(open, |a| a.span.end);
            let mut args = group.into_iter();
            let (source, source_span) = match args.next() {
                Some(Arg { key: None, value: Value { kind: ValueKind::Name(id), span }, .. }) => (id, span),
                first => {
                    let at = first.map_or(i..end, |a| a.span);
                    let d = Diagnostic::error(at, "a citation names a source first: `@cite(source, …)`");
                    self.out.report(d);
                    continue;
                }
            };
            let mut keyed: Vec<Arg> = Vec::new();
            let mut set = std::collections::HashSet::new();
            for arg in args {
                let Some(key) = &arg.key else {
                    self.out.report(Diagnostic::error(arg.span.clone(), "write `key=value`"));
                    continue;
                };
                if !set.insert(key.clone()) {
                    self.out.report(Diagnostic::error(arg.span.clone(), format!("`{key}` is set twice")));
                    continue;
                }
                keyed.push(arg);
            }
            cited.push(Cited { source, source_span, args: keyed, span });
        }
        if cited.is_empty() {
            if self.out.diagnostics_since(mark).is_empty() {
                self.out.report(Diagnostic::error(i..end, "a citation names a source: `@cite(source)`"));
            }
            self.text(i..end);
        } else {
            self.node(InlineKind::Cite(cited), i..end);
        }
        end
    }

    /// `@ref(label)`, from `i`, its `(` at `open`: a cross-reference.
    fn reference(&mut self, i: usize, open: usize) -> usize {
        let Some(close) = self.v[open + 1..].find(')').map(|c| open + 1 + c) else {
            let d = Diagnostic::error(i..open + 1, "`@ref(` isn't closed").help("write `@ref(label)`");
            let mark = self.out.mark();
            return self.unclosed(ScopeKind::Reference, i..open + 1, mark, d);
        };
        let (label, end) = (&self.v[open + 1..close], close + 1);
        self.out.scope(ScopeKind::Reference, i..open + 1, open + 1..close, Some(close..end));
        if label.is_empty() || !label.bytes().all(is_label_byte) {
            let d = Diagnostic::error(i..end, format!("`{label}` isn't a label"))
                .help("a label is letters, digits, `-`, `_`, `:` and `.`");
            self.out.report(d);
            self.text(i..end);
        } else {
            self.node(InlineKind::Ref(label.to_owned()), i..end);
        }
        end
    }

    /// `<https://…>` (any scheme) or `<name@domain>`: a link to what it
    /// holds, which has no spaces.
    fn autolink(&mut self, i: usize) -> usize {
        let rest = &self.v[i + 1..];
        let inner = rest.find(['>', '<', ' ', '\t']).filter(|&p| rest.as_bytes()[p] == b'>').map(|p| &rest[..p]);
        if let Some(inner) = inner.filter(|_| !self.in_link()) {
            let is_uri = inner.split_once(':').is_some_and(|(scheme, _)| {
                (2..=32).contains(&scheme.len())
                    && scheme.as_bytes()[0].is_ascii_alphabetic()
                    && scheme.bytes().all(|c| c.is_ascii_alphanumeric() || b"+.-".contains(&c))
            });
            let is_email = !is_uri
                && inner.split_once('@').is_some_and(|(name, domain)| {
                    !name.is_empty() && domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.')
                });
            if is_uri || is_email {
                let end = i + inner.len() + 2;
                self.out.scope(ScopeKind::Autolink, i..i + 1, i + 1..end - 1, Some(end - 1..end));
                let url = if is_email { format!("mailto:{inner}") } else { inner.to_owned() };
                let text = Inline { kind: InlineKind::Text(inner.to_owned()), span: i + 1..end - 1 };
                self.node(InlineKind::Link { url, title: None, children: vec![text] }, i..end);
                return end;
            }
        }
        self.text(i..i + 1);
        i + 1
    }
}

fn run_len(b: &[u8], i: usize, ch: u8) -> usize {
    b[i..].iter().take_while(|&&c| c == ch).count()
}

/// A link's or image's destination, read.
struct Destination {
    url: String,
    title: Option<String>,
    /// The title's `"…"`.
    title_span: Option<Span>,
    /// Just past its `)`.
    end: usize,
}

/// The parentheses of a stretch of text without spaces, paired. The `](`s
/// in it share one reading: how a `(` pairs depends only on what follows
/// it, so many of them take no longer than the text.
#[derive(Default)]
struct Parens {
    span: Span,
    /// Where the `)` of each `(` that has one is.
    close: std::collections::HashMap<usize, usize>,
    /// The last `(` that has none.
    left_open: Option<usize>,
}

impl Parens {
    /// From the `(` at `from` of `b` to the `)` closing it, or to a space
    /// or the end; `\x` is passed over.
    fn read(b: &[u8], from: usize) -> Parens {
        let mut close = std::collections::HashMap::new();
        let mut open = Vec::new();
        let mut j = from;
        while j < b.len() && !b[j].is_ascii_whitespace() {
            match b[j] {
                b'\\' if b.get(j + 1).is_some_and(u8::is_ascii_punctuation) => j += 1,
                b'(' => open.push(j),
                b')' => {
                    close.extend(open.pop().map(|o| (o, j)));
                    if open.is_empty() {
                        break;
                    }
                }
                _ => {}
            }
            j += 1;
        }
        Parens { span: from..j, close, left_open: open.pop() }
    }
}

/// Pairs the delimiters after `bottom` into styles: each closer with the
/// nearest opener of its kind before it. `~` and `^` hold no spaces.
///
/// The tokens are taken in order onto `toks`, so that a style is made at
/// its end. A closer that finds no opener leaves a floor for its kind: no
/// later closer of the kind can pair with anything below it, as openers
/// only shrink and what lies between only grows. So each token is passed
/// over a bounded number of times, however many markers go unmatched.
fn emphasis(toks: &mut Vec<Tok>, bottom: usize, v: &str, out: &mut Out) {
    let rest = toks.split_off(bottom);
    // Per kind (the character, and the length when it must match exactly):
    // the index of `toks` below which no opener pairs with it.
    let mut floors: Vec<((u8, usize), usize)> = Vec::new();
    for t in rest {
        let Tok::Delim(mut closer) = t else {
            toks.push(t);
            continue;
        };
        if !closer.can_close || closer.len == 0 {
            toks.push(Tok::Delim(closer));
            continue;
        }
        let ch = closer.ch;
        let exact = ch != b'*';
        let kind = (ch, if exact { closer.len } else { 0 });
        loop {
            let floor = floors.iter().find(|f| f.0 == kind).map_or(bottom, |f| f.1);
            let opener = (floor..toks.len()).rev().find(|&o| matches!(&toks[o], Tok::Delim(d) if opens(d, &closer, v)));
            let Some(o) = opener else {
                // It may still open for a later closer.
                let floor = toks.len() + usize::from(!closer.can_open);
                match floors.iter_mut().find(|f| f.0 == kind) {
                    Some(f) => f.1 = floor,
                    None => floors.push((kind, floor)),
                }
                toks.push(Tok::Delim(closer));
                break;
            };
            let children = to_inlines(toks.drain(o + 1..).collect(), v);
            let Tok::Delim(od) = &mut toks[o] else { unreachable!() };
            let k = if exact {
                closer.len
            } else if od.len >= 2 && closer.len >= 2 {
                2
            } else {
                1
            };
            od.len -= k;
            let start = od.start + od.len;
            if od.len == 0 {
                toks.pop();
            }
            let end = closer.start + k;
            closer.start += k;
            closer.len -= k;
            let (kind, scope) = style(ch, k, children);
            out.scope(scope, start..start + k, start + k..end - k, Some(end - k..end));
            toks.push(Tok::Node(Inline { kind, span: start..end }));
            // What comes next goes where what the style took was.
            for f in &mut floors {
                f.1 = f.1.min(toks.len());
            }
            if closer.len == 0 {
                break;
            }
        }
    }
}

/// Whether `d` opens a style that `closer` closes: of its character, and,
/// but for `*`, of its length; `~` and `^` hold no spaces.
fn opens(d: &Delim, closer: &Delim, v: &str) -> bool {
    d.ch == closer.ch
        && d.can_open
        && d.len > 0
        && (d.ch == b'*'
            || (d.len == closer.len && (d.len == 2 || !v[d.start + d.len..closer.start].contains(char::is_whitespace))))
}

/// The style a pair of `ch` markers `k` long makes, and its scope.
fn style(ch: u8, k: usize, children: Vec<Inline>) -> (InlineKind, ScopeKind) {
    match (ch, k) {
        (b'~', 1) => (InlineKind::Sub(children), ScopeKind::Subscript),
        (b'~', _) => (InlineKind::Strike(children), ScopeKind::Strike),
        (b'=', _) => (InlineKind::Highlight(children), ScopeKind::Highlight),
        (b'^', _) => (InlineKind::Sup(children), ScopeKind::Superscript),
        (_, 1) => (InlineKind::Emph(children), ScopeKind::Emphasis),
        _ => (InlineKind::Strong(children), ScopeKind::Strong),
    }
}

/// The tokens as inlines; unmatched markers become text.
fn to_inlines(toks: Vec<Tok>, v: &str) -> Vec<Inline> {
    let mut out: Vec<Inline> = Vec::new();
    for t in toks {
        let span = match t {
            Tok::Node(n) => {
                out.push(n);
                continue;
            }
            Tok::Text(span) | Tok::ColorOpen { span, .. } | Tok::BracketOpen { span, .. } => span,
            Tok::Delim(d) => d.start..d.start + d.len,
        };
        if span.is_empty() {
            continue;
        }
        match out.last_mut() {
            Some(Inline { kind: InlineKind::Text(t), span: prev }) if prev.end == span.start => {
                t.push_str(&v[span.clone()]);
                prev.end = span.end;
            }
            _ => out.push(Inline { kind: InlineKind::Text(v[span.clone()].to_owned()), span }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use InlineKind::*;

    /// `s` read as a paragraph's lines: its inlines, and what is wrong.
    fn parse(s: &str) -> (Vec<Inline>, Vec<Diagnostic>) {
        let mut lines = Vec::new();
        let mut start = 0;
        for l in s.split('\n') {
            lines.push((start..start + l.trim_end().len(), start + l.len()));
            start += l.len() + 1;
        }
        let mut out = Out::default();
        let inlines = super::lines(s, &lines, &mut out);
        (inlines, out.diagnostics)
    }

    fn parse_one(s: &str) -> Vec<Inline> {
        parse(s).0
    }

    /// What is wrong in `s`: the source of each error, and its message.
    fn errors(s: &str) -> Vec<(&str, String)> {
        parse(s).1.into_iter().map(|d| (&s[d.span.clone()], d.to_string())).collect()
    }

    /// A compact rendering: styles as their markers' names around their
    /// children, text as it is.
    fn show(inlines: &[Inline]) -> String {
        inlines
            .iter()
            .map(|i| {
                let inner = || show(i.children());
                match &i.kind {
                    Text(t) => t.clone(),
                    Escape(c) => format!("\\{c}"),
                    SoftBreak => "<sb>".into(),
                    HardBreak => "<hb>".into(),
                    Code { code, .. } => format!("<code {code}>"),
                    Math { math, .. } => format!("<math {math}>"),
                    Emph(_) => format!("<em {}>", inner()),
                    Strong(_) => format!("<strong {}>", inner()),
                    Strike(_) => format!("<strike {}>", inner()),
                    Highlight(_) => format!("<mark {}>", inner()),
                    Sub(_) => format!("<sub {}>", inner()),
                    Sup(_) => format!("<sup {}>", inner()),
                    InlineKind::Color { color, background, .. } => {
                        let bg = if *background { "bg" } else { "" };
                        format!("<{bg}{:02x}{:02x}{:02x} {}>", color.r, color.g, color.b, inner())
                    }
                    Link { url, title, .. } => {
                        let title = title.as_ref().map_or(String::new(), |t| format!(" \"{t}\""));
                        format!("<a {url}{title} {}>", inner())
                    }
                    Ref(l) => format!("<ref {l}>"),
                    Cite(cited) => {
                        let one = |c: &Cited| {
                            let args = c.args.iter().map(|a| format!(" {}", a.key.as_deref().unwrap_or_default()));
                            format!("{}{}", c.source, args.collect::<String>())
                        };
                        format!("<cite {}>", cited.iter().map(one).collect::<Vec<_>>().join("; "))
                    }
                    FootnoteRef(id) => format!("<fn {id}>"),
                }
            })
            .collect()
    }

    fn p(s: &str) -> String {
        show(&parse_one(s))
    }

    #[test]
    fn emphasis_and_strong() {
        assert_eq!(p("a *b* **c** ***d***"), "a <em b> <strong c> <em <strong d>>");
        assert_eq!(p("*a **b** c* in*side*word"), "<em a <strong b> c> in<em side>word");
    }

    #[test]
    fn underscores_are_text() {
        assert_eq!(p("_a_ __b__ snake_case"), "_a_ __b__ snake_case");
    }

    #[test]
    fn markers_open_before_text_and_close_after_it() {
        assert_eq!(p("2 * 3 * 4"), "2 * 3 * 4");
        assert_eq!(p("**open and ****four"), "**open and ****four");
        assert_eq!(p("*a *b"), "*a *b");
    }

    #[test]
    fn strike_highlight_sub_and_sup() {
        assert_eq!(p("~~gone~~ ==marked== H~2~O m^2^"), "<strike gone> <mark marked> H<sub 2>O m<sup 2>");
        assert_eq!(p("~a b~ ^a b^ ===x=== ~~~x~~~"), "~a b~ ^a b^ ===x=== ~~~x~~~");
    }

    #[test]
    fn code_is_taken_as_written() {
        assert_eq!(p("`a *b*` `` a`b `` `open"), "<code a *b*> <code  a`b > `open");
        assert_eq!(p("`a\nb`"), "`a<sb>b`");
    }

    #[test]
    fn dollars_always_open_math() {
        assert_eq!(p("$x^2$ costs $5 or $ 6 $"), "<math x^2> costs <math 5 or > 6 $");
        assert_eq!(p("\\$5 and $a \\$ b$"), "\\$5 and <math a \\$ b>");
        assert_eq!(p("$$ and $a\nb$"), "$$ and $a<sb>b$");
    }

    #[test]
    fn colors() {
        assert_eq!(p("{red}a *b*{/} {bg:#ffff00}c{/} {Red}d"), "<ff0000 a <em b>> <bgffff00 c> {Red}d");
        assert_eq!(p("{hello} {/} {red}open"), "{hello} {/} {red}open");
        assert_eq!(p("{blue}a {red}b{/} c{/}"), "<0000ff a <ff0000 b> c>");
    }

    #[test]
    fn links() {
        assert_eq!(p("[a *b*](x.rin \"T\")"), "<a x.rin \"T\" a <em b>>");
        assert_eq!(p("[a] [b](no [c](x 'T') [d](<x>)"), "[a] [b](no [c](x 'T') <a <x> d>");
        assert_eq!(p("[a](x\ny)"), "[a](x<sb>y)");
        assert_eq!(p("[[a](x)](y)"), "[<a x a>](y)");
        // A `]` with no `(` after it leaves the next link be.
        assert_eq!(p("[a]x[b](u) [c] [d](v)"), "[a]x<a u b> [c] <a v d>");
    }

    #[test]
    fn addresses_hold_balanced_parentheses() {
        assert_eq!(p("[w](https://e.x/R_(lang)) [d](f(g(1))(2))."), "<a https://e.x/R_(lang) w> <a f(g(1))(2) d>.");
        assert_eq!(p("[a](u(1) \"T (x\")) [b](())"), "<a u(1) \"T (x\" a>) <a () b>");
        assert_eq!(p("[a](u) [b](u))"), "<a u a> <a u b>)");
        // Escaped, neither counts.
        assert_eq!(p("[a](a\\)b) [b](a\\(b) [c](\\(a\\)(b))"), "<a a)b a> <a a(b b> <a (a)(b) c>");
        // One left open leaves no link, and what it holds may be one.
        assert_eq!(p("[w](https://e.x/R_(lang) x"), "[w](https://e.x/R_(lang) x");
        assert_eq!(p("[w](u(1\\)) x"), "[w](u(1\\)) x");
        assert_eq!(p("[w](u(1 \"T\")"), "[w](u(1 \"T\")");
        assert_eq!(p("[x](a[y](b)"), "[x](a<a b y>");
        assert_eq!(p("[x](a[y](b \"T\")"), "[x](a<a b \"T\" y>");
        assert_eq!(p("[x](a[y](b)c"), "[x](a<a b y>c");
        // Other text's have no say in an address, nor an address's in it.
        assert_eq!(p("([a](u)) (see [b](v(1)))"), "(<a u a>) (see <a v(1) b>)");
    }

    #[test]
    fn addresses_are_read_once_however_they_nest() {
        let n = 50_000;
        for (s, links) in [
            (format!("[a]{}{}", "(".repeat(n), ")".repeat(n)), 1),
            (format!("{}{}", "[a](".repeat(n), ")".repeat(n)), 1),
            ("[a](".repeat(n), 0),
            (format!("{}[x](u){}{}", "[".repeat(n), "](".repeat(n), ")".repeat(n)), 1),
            (format!("{}{}", "[".repeat(n), "](u(1))".repeat(n)), 1),
            ("[a](u(1)) ".repeat(n), n),
            ("[a](u(1".repeat(n), 0),
            ("[a](u \"T".repeat(n), 0),
            (format!("{}[x](u){}{}", "![".repeat(n), "](".repeat(n), ")".repeat(n)), 1),
        ] {
            let t = std::time::Instant::now();
            let read = parse(&s).0;
            assert!(t.elapsed() < std::time::Duration::from_secs(5), "{:?}: {}", t.elapsed(), &s[..12]);
            let found = read.iter().filter(|i| matches!(i.kind, Link { .. })).count();
            assert_eq!(found, links, "{}", &s[..12]);
        }
    }

    #[test]
    fn markdown_images_are_told_how_rin_writes_them() {
        fn help(s: &str) -> Vec<(&str, String)> {
            parse(s).1.into_iter().map(|d| (&s[d.span], d.help.unwrap_or_default())).collect()
        }
        assert_eq!(
            help("![A *cat*](c.png){width=50%}"),
            [(
                "![A *cat*](c.png)",
                "write `@img(\"c.png\", caption=\"A cat\")`; `\\!` writes an exclamation mark before a link".to_owned()
            )]
        );
        assert_eq!(help("x ![](a\"b.png \"T\")")[0].1.split(';').next(), Some(r#"write `@img("a\"b.png")`"#));
        // Read as a link, not an image.
        assert_eq!(p("![a](b.png)"), "!<a b.png a>");
        // `!` ending a word, or escaped, is text before a link.
        assert_eq!(help("Wow![a](b) \\![c](d)"), []);
        // Nor is a letter of more than a byte.
        assert_eq!(help("ï[a](b)"), []);
        // One holding a link, which no link may, is told too.
        assert_eq!(
            help("![a [b](c)](d.png)"),
            [(
                "![a [b](c)](d.png)",
                "write `@img(\"d.png\")`; `\\!` writes an exclamation mark before a link".to_owned()
            )]
        );
    }

    #[test]
    fn addresses_are_links_only_in_angle_brackets() {
        assert_eq!(
            p("<https://a.org/x> <me@rin.example>"),
            "<a https://a.org/x https://a.org/x> <a mailto:me@rin.example me@rin.example>"
        );
        assert_eq!(p("https://a.org me@rin.example <a b> <x> a<b"), "https://a.org me@rin.example <a b> <x> a<b");
        assert_eq!(p("[see <https://a.org>](b)"), "<a b see <https://a.org>>");
    }

    #[test]
    fn references_and_footnotes() {
        assert_eq!(
            p("See @ref(fig-1). And @ref(eq:a), a@b.c @ 5 \\@x [^n1]"),
            "See <ref fig-1>. And <ref eq:a>, a@b.c @ 5 \\@x <fn n1>"
        );
        assert_eq!(p("^[note] [^]"), "^[note] [^]");
        assert!(errors("See @ref(fig-1), a@b.c, @ 5 and \\@x.").is_empty());
    }

    #[test]
    fn citations_name_sources_and_what_they_add() {
        assert_eq!(
            p("As @cite(knuth84) and @cite(a, page=\"12\"; b; c, chapter=\"3\") show."),
            "As <cite knuth84> and <cite a page; b; c chapter> show."
        );
        // A citation is on one line.
        assert_eq!(p("@cite(a;\nb)"), "@cite(a;<sb>b)");
        assert_eq!(errors("@cite(a;\nb)"), [("@cite(", "`@cite(` isn't closed; end it with `)`".into())]);
        let s = "See @cite(a, page=\"2\"; b).";
        let inlines = parse_one(s);
        let Inline { kind: InlineKind::Cite(cited), span } = &inlines[1] else { panic!("{inlines:?}") };
        let span = span.clone();
        assert_eq!(&s[span], "@cite(a, page=\"2\"; b)");
        let spans: Vec<(&str, &str)> = cited.iter().map(|c| (&s[c.span.clone()], &s[c.source_span.clone()])).collect();
        assert_eq!(spans, [("a, page=\"2\"", "a"), ("b", "b")]);
        assert!(errors(s).is_empty());
    }

    #[test]
    fn a_citation_is_well_formed() {
        assert_eq!(
            errors("@cite @cite() @cite(page=\"1\"; b, \"x\", page=\"1\", page=\"2\") @cite(a"),
            [
                ("@cite", "`@cite` is written `@cite(source)`".into()),
                ("@cite()", "a citation names a source: `@cite(source)`".into()),
                ("page=\"1\"", "a citation names a source first: `@cite(source, …)`".into()),
                ("\"x\"", "write `key=value`".into()),
                ("page=\"2\"", "`page` is set twice".into()),
                ("@cite(", "`@cite(` isn't closed; end it with `)`".into()),
            ]
        );
        assert_eq!(p("@cite() and @cite(a"), "@cite() and @cite(a", "left as written");
    }

    #[test]
    fn a_command_is_called_and_known() {
        assert_eq!(p("@fig-1 and @ref(a b)"), "@fig-1 and @ref(a b)", "left as written");
        assert_eq!(
            errors("@fig-1. @ref @ref(a b) @nope(x) @ref(open"),
            [
                (
                    "@fig-1",
                    "`@fig-1` isn't a command; refer to a label with `@ref(fig-1)`; write `\\@` for an at sign".into()
                ),
                ("@ref", "`@ref` is written `@ref(label)`".into()),
                ("@ref(a b)", "`a b` isn't a label; a label is letters, digits, `-`, `_`, `:` and `.`".into()),
                (
                    "@nope",
                    "there is no command `@nope`; text holds `@ref(label)` and `@cite(source)`; write `\\@` for an at sign"
                        .into(),
                ),
                ("@ref(", "`@ref(` isn't closed; write `@ref(label)`".into()),
            ]
        );
    }

    #[test]
    fn escapes_and_breaks() {
        assert_eq!(p("\\*a\\* \\q"), "\\*a\\* \\q");
        assert_eq!(p("a  \nb\\\nc"), "a<sb>b<hb>c");
    }

    #[test]
    fn spans_cover_the_source() {
        let s = "a **b** `c`";
        let i = parse_one(s);
        assert_eq!(i[1].span, 2..7);
        assert_eq!(i[1].children()[0].span, 4..5);
        let Code { content, .. } = &i[3].kind else { panic!() };
        assert_eq!(&s[content.clone()], "c");
    }

    #[test]
    fn spans_are_the_sources_across_lines() {
        let src = "one *two\n  three* `four`";
        let (inl, _) = parse(src);
        // Styles end on their line.
        assert!(!inl.iter().any(|i| matches!(i.kind, Emph(_))));
        let code = inl.iter().find(|i| matches!(i.kind, Code { .. })).unwrap();
        assert_eq!(&src[code.span.clone()], "`four`");
        let sb = inl.iter().find(|i| matches!(i.kind, SoftBreak)).unwrap();
        assert_eq!(&src[sb.span.clone()], "\n");
    }

    #[test]
    fn braced_labels() {
        assert_eq!(braced_label("x {#a-1}", 2), Some(("a-1".into(), 8)));
        // Written one way: no space in the braces.
        for no in ["{#}", "{ #a}", "{#a }", "{#a k=v}", "{k=v}", "{#a #b}", "{#a", "{#a\n}"] {
            assert_eq!(braced_label(no, 0), None, "{no}");
        }
    }

    #[test]
    fn unescaping() {
        assert_eq!(unescape(r"a\_b\\c\d"), r"a_b\c\d");
    }

    /// How many styles deep `inlines` nest.
    fn depth(inlines: &[Inline]) -> usize {
        inlines.iter().map(|i| if children_of(i) { 1 + depth(i.children()) } else { 0 }).max().unwrap_or(0)
    }

    fn children_of(i: &Inline) -> bool {
        matches!(
            i.kind,
            Emph(_) | Strong(_) | Strike(_) | Highlight(_) | Sub(_) | Sup(_) | InlineKind::Color { .. } | Link { .. }
        )
    }

    /// `x` in `n` styles: colors, emphasis, strike and highlight in turn
    /// when `mixed`, else colors.
    fn nested(n: usize, mixed: bool) -> String {
        let styles: &[(&str, &str)] =
            if mixed { &[("{red}", "{/}"), ("*", "*"), ("~~", "~~"), ("==", "==")] } else { &[("{red}", "{/}")] };
        let open: String = (0..n).map(|k| styles[k % styles.len()].0).collect();
        let close: String = (0..n).rev().map(|k| styles[k % styles.len()].1).collect();
        format!("{open}x{close}")
    }

    #[test]
    fn styles_nest_at_most_max_nesting_deep() {
        let too_deep = format!("styles, colors and links nest at most {MAX_NESTING} deep");
        for mixed in [false, true] {
            for n in [MAX_NESTING - 1, MAX_NESTING] {
                let src = nested(n, mixed);
                assert_eq!(depth(&parse_one(&src)), n, "{src}");
                assert_eq!(errors(&src), [], "{src}");
            }
            // The style too deep is read as its source.
            let src = nested(MAX_NESTING + 1, mixed);
            let (inlines, d) = parse(&src);
            assert_eq!(depth(&inlines), MAX_NESTING, "{src}");
            assert_eq!(d.len(), 1, "{src}");
            assert_eq!(d[0].message, too_deep);
            let mut innermost = &inlines;
            for _ in 0..MAX_NESTING {
                innermost = match &innermost[0].kind {
                    Emph(c) | Strike(c) | Highlight(c) | InlineKind::Color { children: c, .. } => c,
                    k => panic!("{k:?}"),
                };
            }
            // The 33rd style is a color either way.
            let deepest = "{red}x{/}";
            assert!(matches!(&innermost[..], [Inline { kind: Text(t), .. }] if t == deepest), "{innermost:?}");
            assert_eq!(&src[d[0].span.clone()], deepest);
        }
        // What a style too deep holds is kept, a level up: a formula stays
        // one. Only the style's markers are text.
        let n = MAX_NESTING + 1;
        let src = format!("{}$x$ y{}", "{red}".repeat(n), "{/}".repeat(n));
        let (inlines, d) = parse(&src);
        assert_eq!(d.len(), 1);
        let mut innermost = &inlines;
        for _ in 0..MAX_NESTING {
            let [Inline { kind: InlineKind::Color { children, .. }, .. }] = &innermost[..] else { panic!() };
            innermost = children;
        }
        let kinds: Vec<_> = innermost.iter().map(|i| &i.kind).collect();
        assert!(matches!(kinds[..], [Text(a), Math { .. }, Text(b)] if a == "{red}" && b == " y{/}"), "{kinds:?}");
        // A link is a level too.
        let src = format!("[{}](u)", nested(MAX_NESTING, false));
        assert_eq!(depth(&parse_one(&src)), MAX_NESTING);
        assert_eq!(errors(&src).len(), 1);
        // One too deep, read as text, leaves no scope; an autolink's too.
        for (n, scoped) in [(MAX_NESTING - 1, true), (MAX_NESTING, false)] {
            for link in ["<https://e.x/a>", "[a](https://e.x/a)"] {
                let src = format!("{}{link}{}", "{red}".repeat(n), "{/}".repeat(n));
                let a = crate::analyze(src.as_str());
                let kind = a.scopes()[a.scope_at(src.find("e.x").unwrap())].kind;
                assert_eq!(kind != ScopeKind::Color, scoped, "{n} {link}: {kind:?}");
            }
        }
    }

    #[test]
    fn paragraphs_nested_too_deep_are_each_read_alone() {
        // Each looked over the scopes of every one before it.
        let n = MAX_NESTING + 1;
        let src = format!("{}x{}\n\n", "{red}".repeat(n), "{/}".repeat(n)).repeat(10_000);
        let t = std::time::Instant::now();
        assert_eq!(crate::analyze(src.as_str()).diagnostics().len(), 10_000);
        assert!(t.elapsed() < std::time::Duration::from_secs(5), "{:?}", t.elapsed());
    }

    #[test]
    fn styles_nested_thousands_deep_are_an_error_not_a_crash() {
        for mixed in [false, true] {
            let src = nested(10_000, mixed);
            let (inlines, d) = parse(&src);
            assert_eq!(depth(&inlines), MAX_NESTING);
            assert_eq!(d.len(), 1);
        }
    }

    #[test]
    fn markers_left_unmatched_are_passed_over_once() {
        // Each took time growing with the square of their number.
        for unit in ["a* ", "a*", "a ~", "*a ~", "a~ ", "==a ", "^a ", "a^ "] {
            let src = unit.repeat(100_000);
            let t = std::time::Instant::now();
            parse_one(&src);
            assert!(t.elapsed() < std::time::Duration::from_secs(5), "{unit:?}: {:?}", t.elapsed());
        }
        // An opener after a style ends is still found.
        let i = parse_one("*~~[~*\n~\\*~");
        assert!(matches!(i.last().map(|i| &i.kind), Some(Sub(_))), "{i:?}");
    }

    #[test]
    fn brackets_and_colors_are_matched_without_a_search() {
        // Each `]`, `{/}`, link and autolink searched every token before
        // it.
        let n = 100_000;
        let cases = [
            "$x$]".repeat(n),
            "[a](b) ".repeat(n),
            "$x${/}".repeat(n),
            "<https://a> ".repeat(n),
            format!("{}{}", "[".repeat(n), "[a](b)".repeat(n)),
            format!("{}{}", "[".repeat(n), "<https://a>".repeat(n)),
            format!("{}{}", "[".repeat(n), "](x".repeat(n)),
            // Links in a color nested too deep, read as text: the scopes of
            // each one's destination are forgotten.
            format!(
                "{}{}{}",
                "{red}".repeat(MAX_NESTING + 1),
                "[a](b \"t\") ".repeat(n),
                "{/}".repeat(MAX_NESTING + 1)
            ),
        ];
        for src in cases {
            let t = std::time::Instant::now();
            parse_one(&src);
            assert!(t.elapsed() < std::time::Duration::from_secs(5), "{:?}: {:?}", &src[..12], t.elapsed());
        }
        // A link still holds no link. A link's end
        // leaves the colors it holds open as text, and a color's end the
        // brackets.
        assert!(matches!(
            &parse_one("[[a](b)](c)")[..],
            [Inline { kind: Text(_), .. }, Inline { kind: Link { .. }, .. }, Inline { kind: Text(_), .. }]
        ));
        let i = parse_one("[{red}a](b){/}");
        assert!(matches!(&i[..], [Inline { kind: Link { .. }, .. }, Inline { kind: Text(_), .. }]), "{i:?}");
        let i = parse_one("{red}[a{/}](b)");
        assert!(
            matches!(&i[..], [Inline { kind: InlineKind::Color { .. }, .. }, Inline { kind: Text(_), .. }]),
            "{i:?}"
        );
    }
}
