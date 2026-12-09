//! Inline parsing: emphasis, code, math, color, links, commands
//! (`@ref(label)`, `@cite(source)`), footnote references, escapes and line
//! breaks.
//!
//! Every inline has exactly one way to be written, and nothing becomes markup
//! by guesswork: what isn't written as markup is text.
//!
//! A paragraph's text comes as source ranges, one per line, with whatever
//! prefixes its block takes (`> `, a list item's indentation) left out. They
//! are joined with `\n` into one string to parse, and the spans found are
//! mapped back onto the source at the end.

use crate::ast::{Arg, Cited, Inline, InlineKind, Span, Value, ValueKind, plain_text};
use crate::color::Color;
use crate::commands::{Place, Syntax};
use crate::{Diagnostic, MAX_NESTING};

/// The inlines made of `segments` of `src`, and what is wrong in them.
pub(crate) fn parse(src: &str, segments: &[Span]) -> (Vec<Inline>, Vec<Diagnostic>) {
    parse_in(src, segments, false)
}

/// `parse`, for the text of a `@format(…)` if `formatted`.
pub(crate) fn parse_in(src: &str, segments: &[Span], formatted: bool) -> (Vec<Inline>, Vec<Diagnostic>) {
    let text = segments.iter().map(|s| &src[s.clone()]).collect::<Vec<_>>().join("\n");
    let parser = Parser {
        v: &text,
        toks: Vec::new(),
        brackets: Vec::new(),
        closed_over: 0,
        colors: Vec::new(),
        diagnostics: Vec::new(),
        formatted,
    };
    let (mut inlines, mut diagnostics) = parser.run();
    too_deep_as_text(&mut inlines, &text, &mut diagnostics);
    let map = Mapper::new(segments);
    inlines.iter_mut().for_each(|i| map.inline(i));
    diagnostics.iter_mut().for_each(|d| d.span = map.span(&d.span));
    (inlines, diagnostics)
}

/// Reads each style nested more than [`MAX_NESTING`] deep as text: its
/// markers become text, and what it holds is kept, a level up. The styles
/// are built from the inside out, so how deep each sits is only known once
/// all are built.
fn too_deep_as_text(inlines: &mut Vec<Inline>, v: &str, diagnostics: &mut Vec<Diagnostic>) {
    let mut levels = vec![(inlines, 1)];
    while let Some((level, depth)) = levels.pop() {
        if depth > MAX_NESTING && level.iter_mut().any(|i| children(i).is_some()) {
            let flat = std::mem::take(level).into_iter().flat_map(|i| unstyled(i, v, diagnostics)).collect();
            *level = joined(flat);
            continue;
        }
        levels.extend(level.iter_mut().filter_map(children).map(|c| (c, depth + 1)));
    }
}

/// `i` without the styles it is and holds, their markers as text; an
/// error if it is a style. A level at a time, as they may nest thousands
/// deep.
fn unstyled(i: Inline, v: &str, diagnostics: &mut Vec<Diagnostic>) -> Vec<Inline> {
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

/// Attributes in braces: the key-value pairs, the id and where they end.
pub type Attrs = (Vec<(String, String)>, Option<String>, usize);

/// `{#id key=value key="quoted value"}` at `i` of `v`.
pub fn attrs(v: &str, i: usize) -> Option<Attrs> {
    let rest = v.get(i..)?.strip_prefix('{')?;
    let end = rest.find(['}', '\n']).filter(|&e| rest.as_bytes()[e] == b'}')?;
    let mut pairs = Vec::new();
    let mut id = None;
    let mut s = rest[..end].trim_start();
    while !s.is_empty() {
        if let Some(r) = s.strip_prefix('#') {
            let len = r.bytes().take_while(|&c| is_label_byte(c)).count();
            if len == 0 {
                return None;
            }
            id = Some(r[..len].to_owned());
            s = &r[len..];
        } else {
            let (key, r) = s.split_once('=')?;
            if key.is_empty() || !key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_') {
                return None;
            }
            let (value, after) = match r.strip_prefix('"') {
                Some(q) => q.split_once('"')?,
                None => r.split_at(r.find(char::is_whitespace).unwrap_or(r.len())),
            };
            pairs.push((key.to_owned(), value.to_owned()));
            s = after;
        }
        if !s.is_empty() && !s.starts_with(char::is_whitespace) {
            return None;
        }
        s = s.trim_start();
    }
    Some((pairs, id, i + end + 2))
}

/// Maps offsets in the joined string back to source offsets.
pub(crate) struct Mapper {
    /// Per segment: where it starts in the joined string, where in the
    /// source, and its length.
    segs: Vec<(usize, usize, usize)>,
}

impl Mapper {
    pub(crate) fn new(segments: &[Span]) -> Self {
        let mut at = 0;
        let segs = segments
            .iter()
            .map(|s| {
                let seg = (at, s.start, s.len());
                at += s.len() + 1;
                seg
            })
            .collect();
        Self { segs }
    }

    fn start(&self, v: usize) -> usize {
        let i = self.segs.partition_point(|&(vs, _, _)| vs <= v).saturating_sub(1);
        self.segs.get(i).map_or(v, |&(vs, ss, len)| ss + (v - vs).min(len))
    }

    /// An end falling on a joining newline maps to the end of the line before
    /// it, and one just past it to just past the line's newline.
    pub(crate) fn end(&self, v: usize) -> usize {
        let i = self.segs.partition_point(|&(vs, _, _)| vs < v).saturating_sub(1);
        match self.segs.get(i) {
            Some(&(vs, ss, len)) if v > vs => ss + (v - vs).min(len + 1),
            _ => self.start(v),
        }
    }

    pub(crate) fn span(&self, s: &Span) -> Span {
        self.start(s.start)..self.end(s.end)
    }

    pub(crate) fn arg(&self, a: &mut Arg) {
        a.span = self.span(&a.span);
        self.value(&mut a.value);
    }

    fn value(&self, v: &mut Value) {
        v.span = self.span(&v.span);
        match &mut v.kind {
            ValueKind::List(items) => items.iter_mut().for_each(|v| self.value(v)),
            ValueKind::Call { args, .. } => args.iter_mut().for_each(|a| self.arg(a)),
            ValueKind::Format(inlines) => inlines.iter_mut().for_each(|i| self.inline(i)),
            ValueKind::Name(_) | ValueKind::Str(_) | ValueKind::Number(_) => {}
        }
    }

    fn inline(&self, i: &mut Inline) {
        i.span = self.span(&i.span);
        match &mut i.kind {
            InlineKind::Code { content, .. } | InlineKind::Math { content, .. } => *content = self.span(content),
            InlineKind::Cite(cited) => {
                for c in cited {
                    (c.span, c.source_span) = (self.span(&c.span), self.span(&c.source_span));
                    c.args.iter_mut().for_each(|a| self.arg(a));
                }
            }
            _ => i.children_mut().iter_mut().for_each(|c| self.inline(c)),
        }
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

struct Parser<'a> {
    v: &'a str,
    toks: Vec<Tok>,
    /// Where each `BracketOpen` is in `toks`, innermost last: a `]` finds
    /// its opener without a search.
    brackets: Vec<usize>,
    /// How many of `brackets`, from the bottom, a link has closed over:
    /// links hold no links, so these open none.
    closed_over: usize,
    /// Where each `ColorOpen` is in `toks`, innermost last.
    colors: Vec<usize>,
    /// What is wrong, at places in `v`.
    diagnostics: Vec<Diagnostic>,
    /// Whether `v` is the text of a `@format(…)`.
    formatted: bool,
}

/// Bytes that may start something other than text.
const SPECIAL: &[u8] = b"\\\n`$*~=^{[]@<";

impl Parser<'_> {
    fn run(mut self) -> (Vec<Inline>, Vec<Diagnostic>) {
        let b = self.v.as_bytes();
        let mut i = 0;
        while i < b.len() {
            i = match b[i] {
                b'\\' => self.backslash(i),
                b'\n' => {
                    self.node(InlineKind::SoftBreak, i..i + 1);
                    i + 1
                }
                b'`' => self.code(i),
                b'$' => self.math(i),
                b'*' | b'~' | b'=' | b'^' => self.delim(i),
                b'{' => self.brace(i),
                b'[' => self.open_bracket(i),
                b']' => self.close_bracket(i),
                b'@' => self.command(i),
                b'<' => self.autolink(i),
                _ => {
                    let end = b[i + 1..].iter().position(|c| SPECIAL.contains(c)).map_or(b.len(), |p| i + 1 + p);
                    self.text(i..end);
                    end
                }
            };
        }
        let mut toks = self.toks;
        emphasis(&mut toks, 0, self.v);
        (to_inlines(toks, self.v), self.diagnostics)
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

    /// `\` ending a line, a hard break; before punctuation, that character.
    fn backslash(&mut self, i: usize) -> usize {
        match self.v[i + 1..].chars().next() {
            Some('\n') => self.node(InlineKind::HardBreak, i..i + 2),
            Some(c) if c.is_ascii_punctuation() => self.node(InlineKind::Escape(c), i..i + 2),
            _ => {
                self.text(i..i + 1);
                return i + 1;
            }
        }
        i + 2
    }

    /// `` `code` ``, between runs of as many backticks on one line; what is
    /// between them is the code, as it is.
    fn code(&mut self, i: usize) -> usize {
        let b = self.v.as_bytes();
        let n = run_len(b, i, b'`');
        let mut j = i + n;
        while j < b.len() && b[j] != b'\n' {
            if b[j] != b'`' {
                j += 1;
                continue;
            }
            let m = run_len(b, j, b'`');
            if m == n {
                let content = i + n..j;
                let code = self.v[content.clone()].to_owned();
                self.node(InlineKind::Code { code, content }, i..j + n);
                return j + n;
            }
            j += m;
        }
        self.text(i..i + n);
        i + n
    }

    /// `$math$` on one line, to the next `$` not escaped; `\$` is a dollar,
    /// and `$$`, which only display math starts, is text.
    fn math(&mut self, i: usize) -> usize {
        let b = self.v.as_bytes();
        if b.get(i + 1) == Some(&b'$') {
            self.text(i..i + 2);
            return i + 2;
        }
        let mut j = i + 1;
        while j < b.len() && b[j] != b'\n' {
            match b[j] {
                b'\\' => j += 2,
                b'$' => {
                    let content = i + 1..j;
                    let math = self.v[content.clone()].to_owned();
                    let formula = Box::new(crate::math::parse(&math, crate::math::Mode::Inline));
                    self.node(InlineKind::Math { math, content, formula }, i..j + 1);
                    return j + 1;
                }
                _ => j += 1,
            }
        }
        self.text(i..i + 1);
        i + 1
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
        let can_close = self.v[..i].chars().next_back().is_some_and(|c| !c.is_whitespace());
        self.toks.push(Tok::Delim(Delim { ch, start: i, len: n, can_open, can_close }));
        i + n
    }

    /// `{color}`, `{bg:color}` and `{/}`; text when it is none of them.
    fn brace(&mut self, i: usize) -> usize {
        let rest = &self.v[i + 1..];
        if let Some(p) = rest.find(['}', '\n', '{']).filter(|&p| rest.as_bytes()[p] == b'}' && p <= 64) {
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

    /// Closes the innermost open color at `end`, if there is one.
    fn close_color(&mut self, end: usize) -> bool {
        let Some(o) = self.colors.pop() else { return false };
        // The brackets it holds are left as text.
        while self.brackets.last().is_some_and(|&b| b > o) {
            self.forget_bracket();
        }
        emphasis(&mut self.toks, o + 1, self.v);
        let children = to_inlines(self.toks.drain(o + 1..).collect(), self.v);
        let Some(Tok::ColorOpen { span, color, background }) = self.toks.pop() else { unreachable!() };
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
        let Some((url, title, end)) = destination(self.v, i + 1).filter(|_| active) else {
            self.toks[o] = Tok::Text(open);
            self.text(i..i + 1);
            return i + 1;
        };
        // Colors left open in its text are text.
        while self.colors.last().is_some_and(|&c| c > o) {
            self.colors.pop();
        }
        emphasis(&mut self.toks, o + 1, self.v);
        let children = to_inlines(self.toks.drain(o + 1..).collect(), self.v);
        self.toks.pop();
        if let Some(bang) = self.markdown_image(o, open.start) {
            let caption = plain_text(&children);
            let call = match caption.trim() {
                "" => format!("@img({})", crate::args::quoted(&url)),
                c => format!("@img({}, caption={})", crate::args::quoted(&url), crate::args::quoted(c)),
            };
            self.diagnostics.push(
                Diagnostic::error(bang..end, "Rin writes an image as `@img(…)`, on a line of its own")
                    .help(format!("write `{call}`; `\\!` writes an exclamation mark before a link")),
            );
        }
        self.closed_over = self.brackets.len();
        self.node(InlineKind::Link { url, title, children }, open.start..end);
        end
    }

    /// Where the `!` is that makes the link whose `[` is `toks[o]`, at
    /// `open`, Markdown's image: one written as text right before it, where
    /// a word starts.
    fn markdown_image(&self, o: usize, open: usize) -> Option<usize> {
        let bang = open.checked_sub(1).filter(|&b| self.v.as_bytes()[b] == b'!')?;
        let written = o.checked_sub(1).is_some_and(|t| matches!(&self.toks[t], Tok::Text(s) if s.end == open));
        let starts_word = self.v[..bang].chars().next_back().is_none_or(|c| !c.is_alphanumeric() && c != '_');
        (written && starts_word).then_some(bang)
    }

    /// `@name(…)`, a command, where a word starts: `me@example.org` is
    /// text, and so is an `@` before anything but a letter.
    fn command(&mut self, i: usize) -> usize {
        let b = self.v.as_bytes();
        let starts_word = self.v[..i].chars().next_back().is_none_or(|c| !c.is_alphanumeric() && c != '_');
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
                self.diagnostics.push(
                    Diagnostic::error(i..i + 1 + len, format!("`@{label}` isn't a command"))
                        .help(format!("refer to a label with `@ref({label})`; write `\\@` for an at sign")),
                );
                self.text(i..i + 1 + len);
                return i + 1 + len;
            }
        };
        self.diagnostics.push(error);
        self.text(i..open);
        open
    }

    /// `@cite(…)`, from `i`, its `(` at `open`: sources separated by `;`,
    /// each with its `key=value`s after a `,`.
    fn citation(&mut self, i: usize, open: usize) -> usize {
        // A citation in a `@format(…)`'s text is an error wherever it is:
        // what it adds is read as already nested as deep as allowed, so it
        // holds no `@format(…)` and text and arguments don't nest in turn.
        let depth = if self.formatted { MAX_NESTING } else { 0 };
        let parsed = crate::args::parse_in(self.v, open, true, depth);
        self.diagnostics.extend(parsed.diagnostics);
        let Some(end) = parsed.end else {
            self.diagnostics.push(Diagnostic::error(i..open + 1, "`@cite(` isn't closed").help("end it with `)`"));
            self.text(i..open + 1);
            return open + 1;
        };
        let mut cited = Vec::new();
        for group in parsed.groups {
            let span = group.first().map_or(open, |a| a.span.start)..group.last().map_or(open, |a| a.span.end);
            let mut args = group.into_iter();
            let (source, source_span) = match args.next() {
                Some(Arg { key: None, value: Value { kind: ValueKind::Name(id), span }, .. }) => (id, span),
                first => {
                    let at = first.map_or(i..end, |a| a.span);
                    let d = Diagnostic::error(at, "a citation names a source first: `@cite(source, …)`");
                    self.diagnostics.push(d);
                    continue;
                }
            };
            let mut keyed: Vec<Arg> = Vec::new();
            for arg in args {
                match &arg.key {
                    None => self.diagnostics.push(Diagnostic::error(arg.span.clone(), "write `key=value`")),
                    Some(k) if keyed.iter().any(|a| a.key.as_ref() == Some(k)) => {
                        self.diagnostics.push(Diagnostic::error(arg.span.clone(), format!("`{k}` is set twice")));
                    }
                    Some(_) => keyed.push(arg),
                }
            }
            cited.push(Cited { source, source_span, args: keyed, span });
        }
        if cited.is_empty() {
            if !self.diagnostics.iter().any(|d| d.span.start >= i && d.span.end <= end) {
                self.diagnostics.push(Diagnostic::error(i..end, "a citation names a source: `@cite(source)`"));
            }
            self.text(i..end);
        } else {
            self.node(InlineKind::Cite(cited), i..end);
        }
        end
    }

    /// `@ref(label)`, from `i`, its `(` at `open`: a cross-reference.
    fn reference(&mut self, i: usize, open: usize) -> usize {
        let rest = &self.v[open + 1..];
        let Some(close) = rest.find([')', '\n']).filter(|&c| rest.as_bytes()[c] == b')') else {
            self.diagnostics.push(Diagnostic::error(i..open + 1, "`@ref(` isn't closed").help("write `@ref(label)`"));
            self.text(i..open + 1);
            return open + 1;
        };
        let (label, end) = (&rest[..close], open + close + 2);
        if label.is_empty() || !label.bytes().all(is_label_byte) {
            let d = Diagnostic::error(i..end, format!("`{label}` isn't a label"))
                .help("a label is letters, digits, `-`, `_`, `:` and `.`");
            self.diagnostics.push(d);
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
        let inner = rest.find(['>', '<', ' ', '\t', '\n']).filter(|&p| rest.as_bytes()[p] == b'>').map(|p| &rest[..p]);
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

/// `(url)` or `(url "title")` at `i`, on one line: the address (no spaces,
/// its parentheses balanced), the title and where it ends.
fn destination(v: &str, i: usize) -> Option<(String, Option<String>, usize)> {
    let b = v.as_bytes();
    if b.get(i) != Some(&b'(') {
        return None;
    }
    let start = i + 1;
    let mut j = start;
    let mut depth = 0usize;
    while j < b.len() {
        match b[j] {
            b'\\' if b.get(j + 1).is_some_and(u8::is_ascii_punctuation) => j += 1,
            b'(' => depth += 1,
            b')' if depth == 0 => break,
            b')' => depth -= 1,
            c if c.is_ascii_whitespace() => break,
            _ => {}
        }
        j += 1;
    }
    let url = unescape(&v[start..j]);
    let mut title = None;
    if b.get(j) == Some(&b' ') {
        let q = j + 1 + b[j + 1..].iter().take_while(|&&c| c == b' ').count();
        if b.get(q) != Some(&b'"') {
            return None;
        }
        let mut k = q + 1;
        while *b.get(k)? != b'"' {
            if b[k] == b'\n' {
                return None;
            }
            k += if b[k] == b'\\' { 2 } else { 1 };
        }
        title = Some(unescape(&v[q + 1..k]));
        j = k + 1;
    }
    (b.get(j) == Some(&b')')).then(|| (url, title, j + 1))
}

/// Pairs the delimiters after `bottom` into styles: each closer with the
/// nearest opener of its kind before it. `~` and `^` hold no spaces.
///
/// The tokens are taken in order onto `toks`, so that a style is made at
/// its end. A closer that finds no opener leaves a floor for its kind: no
/// later closer of the kind can pair with anything below it, as openers
/// only shrink and what lies between only grows. So each token is passed
/// over a bounded number of times, however many markers go unmatched.
fn emphasis(toks: &mut Vec<Tok>, bottom: usize, v: &str) {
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
            toks.push(Tok::Node(Inline { kind: style(ch, k, children), span: start..end }));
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

/// The style a pair of `ch` markers `k` long makes.
fn style(ch: u8, k: usize, children: Vec<Inline>) -> InlineKind {
    match (ch, k) {
        (b'~', 1) => InlineKind::Sub(children),
        (b'~', _) => InlineKind::Strike(children),
        (b'=', _) => InlineKind::Highlight(children),
        (b'^', _) => InlineKind::Sup(children),
        (_, 1) => InlineKind::Emph(children),
        _ => InlineKind::Strong(children),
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

    fn parse_one(s: &str) -> Vec<Inline> {
        parse(s, std::slice::from_ref(&(0..s.len()))).0
    }

    /// What is wrong in `s`: the source of each error, and its message.
    fn errors(s: &str) -> Vec<(&str, String)> {
        let (_, d) = parse(s, std::slice::from_ref(&(0..s.len())));
        d.into_iter().map(|d| (&s[d.span.clone()], d.to_string())).collect()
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
        assert_eq!(p("[b](u(1)) [c](a\\)b)"), "<a u(1) b> <a a)b c>");
        assert_eq!(p("[a] [b](no [c](x 'T') [d](<x>)"), "[a] [b](no [c](x 'T') <a <x> d>");
        assert_eq!(p("[a](x\ny)"), "[a](x<sb>y)");
        assert_eq!(p("[[a](x)](y)"), "[<a x a>](y)");
    }

    #[test]
    fn markdown_images_are_told_how_rin_writes_them() {
        fn help(s: &str) -> Vec<(&str, String)> {
            let (_, d) = parse(s, std::slice::from_ref(&(0..s.len())));
            d.into_iter().map(|d| (&s[d.span], d.help.unwrap_or_default())).collect()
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
            p("As @cite(knuth84) and @cite(a, page=\"12\"; b;\nc, chapter=\"3\") show."),
            "As <cite knuth84> and <cite a page; b; c chapter> show."
        );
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
        assert_eq!(p("a  \nb\\\nc"), "a  <sb>b<hb>c");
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
    fn spans_map_across_segments() {
        // Two lines of a quote, `> ` left out of each.
        let src = "> one *two\n> three* four";
        let (inl, _) = parse(src, &[2..10, 13..src.len()]);
        let em = inl.iter().find(|i| matches!(i.kind, Emph(_))).unwrap();
        assert_eq!(&src[em.span.clone()], "*two\n> three*");
        assert_eq!(&src[em.children()[1].span.clone()], "\n");
    }

    #[test]
    fn attributes() {
        assert_eq!(
            attrs("{#a k=v q=\"x y\"}", 0),
            Some((vec![("k".into(), "v".into()), ("q".into(), "x y".into())], Some("a".into()), 16))
        );
        assert_eq!(attrs("{#}", 0), None);
        assert_eq!(attrs("{k=v}x", 0).map(|a| a.2), Some(5));
        assert_eq!(attrs("{k}", 0), None);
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
            let (inlines, d) = parse(&src, std::slice::from_ref(&(0..src.len())));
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
        let (inlines, d) = parse(&src, std::slice::from_ref(&(0..src.len())));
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
    }

    #[test]
    fn styles_nested_thousands_deep_are_an_error_not_a_crash() {
        for mixed in [false, true] {
            let src = nested(10_000, mixed);
            let (inlines, d) = parse(&src, std::slice::from_ref(&(0..src.len())));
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
