//! Command arguments: what `@source(…)`, `@cite(…)` and the calls in them
//! hold.
//!
//! Arguments are `value` or `key=value`, separated by `,` (and groups of
//! them by `;`, where a command takes several), and spaces or
//! line breaks may come between them (not around `=`). A value is
//! - a name, written as a label is: `book`, a source's id;
//! - a string, `"…"`, taken as written on one line: `\"` and `\\` write a
//!   quote and a backslash;
//! - a number: digits, after a `-` for a negative one, and a `.` and
//!   digits for a fraction: `1984`, `-5`, `0.25`; kept as written, and
//!   read by [`finite`] or [`whole`];
//! - a list, `[a, b]`;
//! - a call, `@person(given="Ada", family="Lovelace")`; `@format(…)` holds
//!   Rin text, its markup kept, to the `)` that closes it: the first that
//!   closes no `(` of the text.
//!
//! What a command makes of its arguments is up to it.
//!
//! Each string, list, call and `@format(…)` is a scope, eager: its opener
//! opens it, and it reads to its own closer. One that nothing closes keeps
//! all that holds it open, to the end of the text: for a block's, before
//! the line that closes it or a block around it, if one does.
//!
//! When the text ends inside a list or a call, what it held so far is kept
//! apart, in [`Parsed::unclosed`], for completion: the arguments a command
//! reads are the same either way.

use crate::ast::{Arg, Value, ValueKind};
use crate::commands::{Place, Syntax};
use crate::inline::is_label_byte;
use crate::scope::{Out, ScopeKind};
use crate::{Diagnostic, MAX_NESTING};

/// `s` as a string argument reads it: in quotes, with `\"` and `\\` for
/// its quotes and backslashes.
pub fn quoted(s: &str) -> String {
    format!("\"{}\"", escaped(s))
}

/// Where the string that `line`, a line's text up to a place in it, leaves
/// open starts: the offset of its `"`, if one is open. A string is on one
/// line, and `\"` and `\\` in it write a quote and a backslash, so the
/// quotes before pair up, or one is open.
pub fn open_string(line: &str) -> Option<usize> {
    let mut opened = None;
    let mut b = line.bytes().enumerate();
    while let Some((i, c)) = b.next() {
        match c {
            b'"' if opened.is_none() => opened = Some(i),
            b'"' => opened = None,
            b'\\' if opened.is_some() => {
                b.next();
            }
            _ => {}
        }
    }
    opened
}

/// `s` as it is written in a string argument, between its quotes: its
/// quotes and backslashes escaped.
pub fn escaped(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '"' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Whether `word` is a number as arguments write one: digits, with `-`
/// before them for a negative one, and `.` and more digits for a fraction:
/// `5`, `-5`, `0.25`, `-1.5`. As math's numbers, with a sign.
fn is_number(word: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    let unsigned = word.strip_prefix('-').unwrap_or(word);
    match unsigned.split_once('.') {
        Some((whole, fraction)) => digits(whole) && digits(fraction),
        None => digits(unsigned),
    }
}

/// The number `n`, as a number argument writes it, as an `f64`: `None`
/// when it is past `f64`'s range. A command that takes any number reads it
/// with this; what it accepts of it is up to it.
pub fn finite(n: &str) -> Option<f64> {
    n.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// The number `n`, as a number argument writes it, as a whole number from
/// 0 to `u32::MAX`; `None` when it has a sign or a fraction, or is larger.
pub fn whole(n: &str) -> Option<u32> {
    if n.bytes().all(|c| c.is_ascii_digit()) { n.parse().ok() } else { None }
}

/// The arguments of a command, from the `(` at `open` of `text`.
#[derive(Clone, Debug, PartialEq)]
pub struct Parsed {
    /// The arguments, in groups that `;` separates where the command takes
    /// several (`@cite(a, page="2"; b)`); one group otherwise, none for `()`.
    pub groups: Vec<Vec<Arg>>,
    /// Just past the `)` that closes them; `None` if nothing does.
    pub end: Option<usize>,
    /// When the text ends inside a list or call, the argument that holds
    /// it, as far as it goes; not in `groups`.
    pub unclosed: Option<Arg>,
    /// Where the text they were read from ends: what is left open runs
    /// there.
    pub(crate) stop: usize,
    /// Whether the text of a `@format(…)` in them holds a `(`, which needs
    /// a `)` of its own.
    pub has_parens: bool,
    pub diagnostics: Vec<Diagnostic>,
}

/// The arguments from the `(` at `open`: groups separated by `;` if
/// `grouped`, else one. The text ends where the arguments may: at the end
/// of their line for a command in text.
pub fn parse(text: &str, open: usize, grouped: bool) -> Parsed {
    let mut out = Out::default();
    let mut parsed = read(text, open, grouped, 0, &mut out);
    parsed.diagnostics = out.diagnostics;
    parsed
}

/// [`parse`], for arguments `depth` lists and calls deep, recording their
/// scopes and diagnostics in `out`: the diagnostics returned are none.
pub(crate) fn read(text: &str, open: usize, grouped: bool, depth: usize, out: &mut Out) -> Parsed {
    read_to(text, open, grouped, depth, &[], out)
}

/// The arguments of a block, which may take lines: [`read`], the text
/// ending before a line that closes one of the open `blocks` too.
pub(crate) fn read_in(text: &str, open: usize, blocks: &[&str], out: &mut Out) -> Parsed {
    read_to(text, open, false, 0, blocks, out)
}

fn read_to(text: &str, open: usize, grouped: bool, depth: usize, blocks: &[&str], out: &mut Out) -> Parsed {
    let mut p = P { blocks, t: text, pos: open + 1, out, depth, line: (1, 0), ended: None, has_parens: false };
    let (groups, end, unclosed) = p.args(grouped);
    Parsed { groups, end, unclosed, stop: p.t.len(), has_parens: p.has_parens, diagnostics: Vec::new() }
}

struct P<'a, 'o> {
    /// The text, up to its end: a line closing one of `blocks` ends it, once
    /// reached.
    t: &'a str,
    blocks: &'a [&'a str],
    pos: usize,
    out: &'o mut Out,
    /// How many lists and calls hold the value here.
    depth: usize,
    /// A place and the end of its line, last found.
    line: (usize, usize),
    /// Set when the text ended where more was needed: the argument, or
    /// else the list or call, it ended in, as far as it went (`None` when
    /// it is no list or call).
    ended: Option<Option<Partial>>,
    has_parens: bool,
}

/// What the text ended inside.
enum Partial {
    Value(Value),
    Arg(Arg),
}

impl P<'_, '_> {
    fn peek(&self) -> Option<u8> {
        self.t.as_bytes().get(self.pos).copied()
    }

    fn space(&mut self) {
        while self.peek().is_some_and(|c| matches!(c, b' ' | b'\t' | b'\n')) && !self.ends_here() {
            self.pos += 1;
        }
    }

    /// Whether the text ends here, at a line break before a line closing
    /// one of `blocks`: if so, nothing is left of it.
    fn ends_here(&mut self) -> bool {
        let next = self.t[self.pos..].strip_prefix('\n');
        let ends =
            next.is_some_and(|line| self.blocks.iter().any(|name| crate::block::after_closer(line, name).is_some()));
        if ends {
            self.t = &self.t[..self.pos];
        }
        ends
    }

    /// Moves to the end of the text.
    fn run_out(&mut self) {
        while let Some(n) = self.t[self.pos..].find('\n') {
            self.pos += n;
            if self.ends_here() {
                return;
            }
            self.pos += 1;
        }
        self.pos = self.t.len();
    }

    /// The end of the line `at` is on. A line is searched once: values on
    /// one line ask for its end in turn.
    fn line_end(&mut self, at: usize) -> usize {
        if !(self.line.0 <= at && at <= self.line.1) {
            self.line = (at, self.t[at..].find('\n').map_or(self.t.len(), |e| at + e));
        }
        self.line.1
    }

    /// The arguments after a `(`, to the `)` closing them: the groups, just
    /// past the `)`, and the argument the text ended in.
    fn args(&mut self, grouped: bool) -> (Vec<Vec<Arg>>, Option<usize>, Option<Arg>) {
        let mut groups: Vec<Vec<Arg>> = Vec::new();
        let mut unclosed: Option<Arg>;
        self.space();
        if self.peek() == Some(b')') {
            return (groups, Some(self.pos + 1), None);
        }
        let mut args = Vec::new();
        let expected = if grouped {
            "`,` between arguments, `;` between sources, or `)` after them"
        } else {
            "`,` between arguments, or `)` after them"
        };
        loop {
            match self.arg() {
                Ok(arg) => {
                    args.push(arg);
                    unclosed = None;
                }
                Err(d) => {
                    self.out.report(d);
                    unclosed = match self.ended.take() {
                        Some(Some(Partial::Arg(arg))) => Some(arg),
                        _ => None,
                    };
                    self.skip(b')');
                }
            }
            // What separates it from the next, or closes them.
            loop {
                self.space();
                match self.peek() {
                    Some(b',') => {
                        self.pos += 1;
                        self.space();
                        break;
                    }
                    Some(b';') if grouped => {
                        groups.push(std::mem::take(&mut args));
                        self.pos += 1;
                        self.space();
                        break;
                    }
                    Some(b')') => {
                        groups.push(args);
                        return (groups, Some(self.pos + 1), None);
                    }
                    None => {
                        groups.push(args);
                        return (groups, None, unclosed);
                    }
                    Some(_) => {
                        let d = self.unexpected(expected);
                        self.pos = d.span.end.max(self.pos + 1);
                        self.out.report(d);
                        self.skip(b')');
                    }
                }
            }
        }
    }

    /// An error at what is here, saying what was `expected`.
    fn unexpected(&self, expected: &str) -> Diagnostic {
        match self.t[self.pos..].chars().next() {
            Some(c) if c != '\n' => {
                Diagnostic::error(self.pos..self.pos + c.len_utf8(), format!("expected {expected}, not `{c}`"))
            }
            _ => Diagnostic::error(self.pos..self.pos, format!("expected {expected}")),
        }
    }

    /// Moves past what is here, a mistake, to the `,` or `;` ending it, or
    /// the `close` (`)` or `]`) ending what holds it. Strings and brackets
    /// in it are passed over whole; one left open takes the rest of the
    /// text.
    fn skip(&mut self, close: u8) {
        let b = self.t.as_bytes();
        let mut depth = 0usize;
        while let Some(c) = self.peek() {
            match c {
                b'\n' if self.ends_here() => return,
                b'\\' if b.get(self.pos + 1) != Some(&b'\n') => self.pos += 1,
                b'"' => match string_end(b, self.pos) {
                    Some(e) => self.pos = e - 1,
                    None => {
                        self.run_out();
                        return;
                    }
                },
                b'(' | b'[' => depth += 1,
                b')' | b']' if depth > 0 => depth -= 1,
                b',' | b';' if depth == 0 => return,
                c if c == close && depth == 0 => return,
                _ => {}
            }
            self.pos = (self.pos + 1).min(b.len());
        }
    }

    /// The run of name bytes here.
    fn word(&self) -> &str {
        let len = self.t.as_bytes()[self.pos..].iter().take_while(|&&c| is_label_byte(c)).count();
        &self.t[self.pos..self.pos + len]
    }

    fn arg(&mut self) -> Result<Arg, Diagnostic> {
        let start = self.pos;
        let key = self.word();
        let keyed = !key.is_empty()
            && key.as_bytes()[0].is_ascii_lowercase()
            && key.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            && self.t.as_bytes().get(start + key.len()) == Some(&b'=');
        let key = keyed.then(|| key.to_owned());
        if let Some(k) = &key {
            self.pos += k.len() + 1;
        }
        let value = match self.value() {
            Ok(value) => value,
            Err(d) => {
                if let Some(Some(Partial::Value(value))) = self.ended.take() {
                    let arg = Arg { key, value, span: start..self.t.len() };
                    self.ended = Some(Some(Partial::Arg(arg)));
                } else if self.ended.is_some() {
                    self.ended = Some(None);
                }
                return Err(d);
            }
        };
        if key.is_none() && matches!(value.kind, ValueKind::Name(_)) {
            let rest = &self.t[self.pos..];
            let after = rest.len() - rest.trim_start_matches([' ', '\t', '\n']).len();
            if rest[after..].starts_with('=') {
                return Err(Diagnostic::error(
                    start..self.pos + after + 1,
                    "write `key=value`: a lowercase key, then `=`, with no spaces around it",
                ));
            }
        }
        Ok(Arg { key, value, span: start..self.pos })
    }

    fn value(&mut self) -> Result<Value, Diagnostic> {
        let start = self.pos;
        if matches!(self.peek(), Some(b'[' | b'@')) && self.depth == MAX_NESTING {
            // Left for the caller to skip.
            let message = format!("lists and calls nest at most {MAX_NESTING} deep");
            return Err(Diagnostic::error(start..start + 1, message));
        }
        let kind = match self.peek() {
            Some(b'"') => ValueKind::Str(self.string()?),
            Some(b'[') => ValueKind::List(self.list()?),
            Some(b'@') => self.call()?,
            Some(c) if c.is_ascii_alphanumeric() || c == b'-' => {
                let word = self.word();
                if is_number(word) {
                    self.pos += word.len();
                    ValueKind::Number(self.t[start..self.pos].to_owned())
                } else if c == b'-' {
                    return Err(self.unexpected("a value"));
                } else {
                    let word = word.to_owned();
                    self.pos += word.len();
                    ValueKind::Name(word)
                }
            }
            None => {
                self.ended = Some(None);
                return Err(self.unexpected("a value"));
            }
            _ => return Err(self.unexpected("a value")),
        };
        Ok(Value { kind, span: start..self.pos })
    }

    /// Notes that what is here is left open: what holds it is too, to the
    /// end of the text.
    fn left_open(&mut self) {
        self.run_out();
        if self.ended.is_none() {
            self.ended = Some(None);
        }
    }

    /// `"…"` here, on one line.
    fn string(&mut self) -> Result<String, Diagnostic> {
        let start = self.pos;
        let Some(end) = string_end(self.t.as_bytes(), start) else {
            let line_end = self.line_end(start);
            self.out.scope(ScopeKind::String, start..start + 1, start + 1..line_end, None);
            self.left_open();
            let d = Diagnostic::error(start..start + 1, "this string isn't closed on its line");
            return Err(d.help("end it with `\"`"));
        };
        self.out.scope(ScopeKind::String, start..start + 1, start + 1..end - 1, Some(end - 1..end));
        self.pos = end;
        let mut out = String::with_capacity(end - start - 2);
        let mut chars = self.t[start + 1..end - 1].chars();
        while let Some(c) = chars.next() {
            match c {
                '\\' => {
                    let n = chars.next();
                    match n {
                        Some(n @ ('"' | '\\')) => out.push(n),
                        Some(n) => {
                            out.push('\\');
                            out.push(n);
                        }
                        None => out.push('\\'),
                    }
                }
                _ => out.push(c),
            }
        }
        Ok(out)
    }

    fn list(&mut self) -> Result<Vec<Value>, Diagnostic> {
        self.depth += 1;
        let start = self.pos;
        let items = self.items();
        self.depth -= 1;
        // Only what is left open ends the text.
        if self.ended.is_none() {
            self.out.scope(ScopeKind::List, start..start + 1, start + 1..self.pos - 1, Some(self.pos - 1..self.pos));
        } else {
            self.out.scope(ScopeKind::List, start..start + 1, start + 1..self.t.len(), None);
        }
        items
    }

    /// The items of the list whose `[` is here, to its `]`. A mistake in
    /// it is passed over to that `]`.
    fn items(&mut self) -> Result<Vec<Value>, Diagnostic> {
        let start = self.pos;
        self.pos += 1;
        let mut items = Vec::new();
        self.space();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(items);
        }
        loop {
            match self.value() {
                Ok(v) => items.push(v),
                Err(d) => {
                    if let Some(ended) = self.ended.take() {
                        if let Some(Partial::Value(v)) = ended {
                            items.push(v);
                        }
                        self.end_in(start, ValueKind::List(items));
                    } else {
                        self.past(b']');
                    }
                    return Err(d);
                }
            }
            self.space();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    self.space();
                }
                Some(b']') => {
                    self.pos += 1;
                    return Ok(items);
                }
                None => {
                    let d = self.unexpected("`,` between items, or `]` after them");
                    self.end_in(start, ValueKind::List(items));
                    return Err(d);
                }
                _ => {
                    let d = self.unexpected("`,` between items, or `]` after them");
                    self.past(b']');
                    return Err(d);
                }
            }
        }
    }

    /// Moves past the `close` ending what holds a mistake here; to the end
    /// of the text if nothing does.
    fn past(&mut self, close: u8) {
        loop {
            self.skip(close);
            match self.peek() {
                Some(c) if c == close => {
                    self.pos += 1;
                    return;
                }
                Some(_) => self.pos += 1,
                None => {
                    self.left_open();
                    return;
                }
            }
        }
    }

    /// Notes that the text ended in the list or call from `start`, which
    /// holds `kind` so far.
    fn end_in(&mut self, start: usize, kind: ValueKind) {
        self.pos = self.t.len();
        self.ended = Some(Some(Partial::Value(Value { kind, span: start..self.t.len() })));
    }

    /// `@name(args)` here, or `@format(Rin text)`.
    fn call(&mut self) -> Result<ValueKind, Diagnostic> {
        let start = self.pos;
        let b = self.t.as_bytes();
        let len = b[start + 1..].iter().take_while(|c| c.is_ascii_alphanumeric()).count();
        let name = &self.t[start + 1..start + 1 + len];
        let open = start + 1 + len;
        if name.is_empty() || b.get(open) != Some(&b'(') {
            return Err(Diagnostic::error(start..open, "a call is written `@name(…)`"));
        }
        if crate::commands::command(name).is_some_and(|c| c.place == Place::Field && c.syntax == Syntax::Text) {
            let line_end = self.line_end(open);
            let mark = self.out.mark();
            let text = crate::inline::format(self.t, open, line_end, self.out);
            self.has_parens |= text.has_parens;
            let Some(close) = text.close else {
                self.out.forget_diagnostics(mark);
                self.out.scope(ScopeKind::Format, start..open + 1, open + 1..line_end, None);
                self.left_open();
                return Err(Diagnostic::error(start..open + 1, "`@format(` isn't closed on its line"));
            };
            self.out.scope(ScopeKind::Format, start..open + 1, open + 1..close, Some(close..close + 1));
            self.pos = close + 1;
            return Ok(ValueKind::Format(text.inlines));
        }
        self.pos = open + 1;
        self.depth += 1;
        let (groups, end, unclosed) = self.args(false);
        self.depth -= 1;
        let Some(end) = end else {
            self.out.scope(ScopeKind::Call, start..open + 1, open + 1..self.t.len(), None);
            let args = groups.into_iter().flatten().chain(unclosed).collect();
            self.end_in(start, ValueKind::Call { name: name.to_owned(), args });
            return Err(Diagnostic::error(start..open + 1, format!("`@{name}(` isn't closed")));
        };
        self.out.scope(ScopeKind::Call, start..open + 1, open + 1..end - 1, Some(end - 1..end));
        self.pos = end;
        Ok(ValueKind::Call { name: name.to_owned(), args: groups.into_iter().flatten().collect() })
    }
}

/// Just past the `"` closing the string whose `"` is at `start` of `b`, on
/// its line.
fn string_end(b: &[u8], start: usize) -> Option<usize> {
    let mut j = start + 1;
    while j < b.len() {
        match b[j] {
            b'\n' => return None,
            b'\\' if b.get(j + 1) != Some(&b'\n') => j += 2,
            b'"' => return Some(j + 1),
            _ => j += 1,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The arguments of `@x(…)` written as `src`, compactly, and the errors.
    fn args(src: &str) -> (String, Vec<String>) {
        let text = format!("@x({src}");
        let parsed = parse(&text, 2, false);
        let shown: Vec<String> = parsed.groups.iter().flatten().map(show_arg).collect();
        let errors = parsed.diagnostics.iter().map(|d| format!("{}: {d}", &text[d.span.clone()])).collect();
        let end = match (&parsed.end, &parsed.unclosed) {
            (Some(_), _) => String::new(),
            (None, None) => " …".to_owned(),
            (None, Some(a)) => format!(" … open {}", show_arg(a)),
        };
        (format!("{}{end}", shown.join(" | ")), errors)
    }

    fn show_arg(a: &Arg) -> String {
        match &a.key {
            Some(k) => format!("{k}={}", show(&a.value)),
            None => show(&a.value),
        }
    }

    fn show(v: &Value) -> String {
        match &v.kind {
            ValueKind::Name(n) => n.clone(),
            ValueKind::Str(s) => format!("{s:?}"),
            ValueKind::Number(n) => format!("#{n}"),
            ValueKind::List(items) => format!("[{}]", items.iter().map(show).collect::<Vec<_>>().join(", ")),
            ValueKind::Call { name, args } => {
                format!("@{name}({})", args.iter().map(show_arg).collect::<Vec<_>>().join(", "))
            }
            ValueKind::Format(inlines) => format!("@format({})", crate::ast::plain_text(inlines)),
        }
    }

    #[test]
    fn open_strings_are_found_with_their_escapes() {
        assert_eq!(open_string("@img(\"my pics/a"), Some(5));
        assert_eq!(open_string("@img(\"a.png\", caption=\"say \\\"hi"), Some(22));
        assert_eq!(open_string("@img(\"a.png\", "), None);
        assert_eq!(open_string("@img(\"a\\\\\""), None, "an escaped backslash, then the closing quote");
    }

    #[test]
    fn values_of_each_kind() {
        let (shown, errors) = args(
            "knuth84, type=book, year=1984, title=\"The \\\"TeX\\\" book\",\n  \
             authors=[@person(given=\"Donald\", family=\"Knuth\"), @org(\"AMS\")], tags=[])",
        );
        assert_eq!(
            shown,
            "knuth84 | type=book | year=#1984 | title=\"The \\\"TeX\\\" book\" | \
             authors=[@person(given=\"Donald\", family=\"Knuth\"), @org(\"AMS\")] | tags=[]"
        );
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(args(")"), (String::new(), vec![]));
        assert_eq!(args("a, b=\"x\\y\")").0, "a | b=\"x\\\\y\"", "a backslash is kept");
    }

    #[test]
    fn format_holds_rin_text() {
        // The first `)` that closes no `(` of its text ends it: those in
        // code, math or a command, or written `\(` and `\)`, don't count.
        let (shown, errors) = args("title=@format(A *study* of (E. `)` coli) and $f(x)$ @ref(a) \\) \\(), year=1984)");
        assert_eq!(shown, "title=@format(A study of (E. ) coli) and f(x) @a ) () | year=#1984");
        assert!(errors.is_empty(), "{errors:?}");
        let (shown, errors) = args("title=@format(of (E. coli)) here)");
        assert_eq!(shown, "title=@format(of (E. coli))");
        assert_eq!(errors, ["h: expected `,` between arguments, or `)` after them, not `h`"]);
        let text = "@x(t=@format(See *it*))";
        let Some(arg) = parse(text, 2, false).groups.concat().pop() else { panic!() };
        let ValueKind::Format(inlines) = arg.value.kind else { panic!() };
        assert_eq!(&text[inlines[1].span.clone()], "*it*", "spans in the text");
    }

    #[test]
    fn mistakes_are_errors_and_the_rest_is_read() {
        // A string left open keeps all that holds it open.
        let (shown, errors) = args("a, year = 1984, title=\"open\n, e=ok)");
        assert_eq!(shown, "a …");
        assert_eq!(
            errors,
            [
                "year =: write `key=value`: a lowercase key, then `=`, with no spaces around it",
                "\": this string isn't closed on its line; end it with `\"`",
            ]
        );
        let (_, errors) = args("b=[1 2], c=@person, d=-x, e=)");
        assert_eq!(
            errors,
            [
                "2: expected `,` between items, or `]` after them, not `2`",
                "@person: a call is written `@name(…)`",
                "-: expected a value, not `-`",
                "): expected a value, not `)`",
            ]
        );
        assert_eq!(args("a, b").0, "a | b …", "not closed");
        assert_eq!(args("a b)").1, ["b: expected `,` between arguments, or `)` after them, not `b`"]);
        assert_eq!(args("a; b)").1, [";: expected `,` between arguments, or `)` after them, not `;`"]);
    }

    #[test]
    fn numbers_are_signed_and_decimal_and_kept_as_written() {
        let (shown, errors) = args("5, -5, 0.25, -1.50, 4294967296, 007, 1.2.3, 2020smith, 1.x, -0)");
        assert_eq!(shown, "#5 | #-5 | #0.25 | #-1.50 | #4294967296 | #007 | 1.2.3 | 2020smith | 1.x | #-0");
        assert!(errors.is_empty(), "{errors:?}");
        for bad in ["-)", "-a)", "--1)", "+1)", ".5)"] {
            assert_eq!(args(bad).1.len(), 1, "{bad}");
        }
        assert_eq!(args("x=1.)").0, "x=1.", "a trailing `.` makes a name");
    }

    #[test]
    fn numbers_are_read_as_each_command_takes_them() {
        assert_eq!(finite("-1.5"), Some(-1.5));
        assert_eq!(finite("0"), Some(0.0));
        assert_eq!(finite(&format!("1{}", "0".repeat(400))), None, "past f64's range");
        assert_eq!(finite(&format!("0.{}1", "0".repeat(400))), Some(0.0), "below it rounds to 0");
        assert_eq!(whole("1984"), Some(1984));
        assert_eq!(whole("4294967295"), Some(u32::MAX));
        for no in ["4294967296", "-1", "1.5", "-0"] {
            assert_eq!(whole(no), None, "{no}");
        }
    }

    #[test]
    fn groups_are_separated_by_semicolons() {
        let text = "@cite(a, page=\"12\"; b;c, chapter=\"3\")";
        let parsed = parse(text, 5, true);
        let groups: Vec<Vec<String>> =
            parsed.groups.iter().map(|g| g.iter().map(|a| text[a.span.clone()].to_owned()).collect()).collect();
        assert_eq!(groups, [vec!["a", "page=\"12\""], vec!["b"], vec!["c", "chapter=\"3\""]]);
        assert_eq!((parsed.end, parsed.diagnostics.len()), (Some(text.len()), 0));
    }

    /// How many lists and calls deep `v` nests.
    fn depth(v: &Value) -> usize {
        match &v.kind {
            ValueKind::List(items) => 1 + items.iter().map(depth).max().unwrap_or(0),
            ValueKind::Call { args, .. } => 1 + args.iter().map(|a| depth(&a.value)).max().unwrap_or(0),
            _ => 0,
        }
    }

    /// `x` in `n` lists, or lists and calls in turn when `mixed`.
    fn nested(n: usize, mixed: bool) -> String {
        let open = |k: usize| if mixed && k % 2 == 1 { "@org(" } else { "[" };
        let close = |k: usize| if mixed && k % 2 == 1 { ")" } else { "]" };
        let opens: String = (0..n).map(open).collect();
        let closes: String = (0..n).rev().map(close).collect();
        format!("{opens}x{closes}")
    }

    #[test]
    fn lists_and_calls_nest_at_most_max_nesting_deep() {
        let too_deep = format!("lists and calls nest at most {MAX_NESTING} deep");
        for mixed in [false, true] {
            for n in [MAX_NESTING - 1, MAX_NESTING] {
                let text = format!("@x(k={}, y)", nested(n, mixed));
                let parsed = parse(&text, 2, false);
                assert_eq!(parsed.diagnostics, [], "{text}");
                assert_eq!(depth(&parsed.groups[0][0].value), n, "{text}");
                assert_eq!(parsed.groups[0].len(), 2);
            }
            // The value too deep is skipped; what follows it is read.
            let text = format!("@x(k={}, y)", nested(MAX_NESTING + 1, mixed));
            let parsed = parse(&text, 2, false);
            assert_eq!(parsed.diagnostics.len(), 1, "{text}");
            assert_eq!(parsed.diagnostics[0].message, too_deep);
            assert_eq!(parsed.end, Some(text.len()));
            assert!(parsed.groups[0].iter().any(|a| show_arg(a) == "y"));
        }
    }

    #[test]
    fn lists_and_calls_nested_thousands_deep_are_an_error_not_a_crash() {
        for mixed in [false, true] {
            let text = format!("@x(k={}, y)", nested(10_000, mixed));
            let parsed = parse(&text, 2, false);
            assert_eq!(parsed.diagnostics.len(), 1);
            assert_eq!(parsed.end, Some(text.len()));
        }
    }

    #[test]
    fn an_unclosed_list_or_call_at_the_end_is_kept_apart() {
        // What it held so far, with the error it always had.
        assert_eq!(
            args("a, b=[1, @person(given=\"A\""),
            ("a … open b=[#1, @person(given=\"A\")]".to_owned(), vec!["@person(: `@person(` isn't closed".to_owned()])
        );
        assert_eq!(
            args("a, [1, 2"),
            ("a … open [#1, #2]".to_owned(), vec![": expected `,` between items, or `]` after them".to_owned()])
        );
        assert_eq!(args("[1, ").0, " … open [#1]");
        assert_eq!(args("x=@org(").0, " … open x=@org()");
        assert_eq!(args("x=[[1, [").0, " … open x=[[#1, []]]");
        // Not a list or call, or not at the end: nothing is kept.
        assert_eq!(args("a, b").0, "a | b …");
        assert_eq!(args("a, \"b").0, "a …");
        assert_eq!(args("a, @per").0, "a …");
        assert_eq!(args("t=@format(*x*").0, " …");
        assert_eq!(args("[1 2], b").0, "b …");
        assert_eq!(args("[1, 2]").0, "[#1, #2] …");
        // Grouped, too.
        let text = "@cite(a; b, page=[\"1\"";
        let parsed = parse(text, 5, true);
        assert_eq!(parsed.groups.len(), 2);
        assert_eq!(parsed.unclosed.map(|a| a.span), Some(text.find("page").unwrap()..text.len()));
    }
}
