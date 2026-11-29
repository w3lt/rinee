//! Inline parsing: emphasis, code, math, color, links, images, references,
//! footnotes, escapes and line breaks.
//!
//! A paragraph's text comes as source ranges, one per line, with whatever
//! prefixes its block takes (`> `, a list item's indentation) left out. They
//! are joined with `\n` into one string to parse, and the spans found are
//! mapped back onto the source at the end.

use std::collections::HashMap;

use crate::ast::{Inline, InlineKind, Span, plain_text};
use crate::color::Color;

/// Link reference definitions, by `link_label`: the URL and the title.
pub type LinkDefs = HashMap<String, (String, Option<String>)>;

/// A link label as definitions and references match it: without case or
/// extra spaces.
pub fn link_label(label: &str) -> String {
    label.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// The inlines made of `segments` of `src`, reference links resolved by `defs`.
pub fn parse(src: &str, segments: &[Span], defs: &LinkDefs) -> Vec<Inline> {
    let text = segments.iter().map(|s| &src[s.clone()]).collect::<Vec<_>>().join("\n");
    let mut inlines = Parser { v: &text, toks: Vec::new(), defs }.run(0);
    let map = Mapper::new(segments);
    inlines.iter_mut().for_each(|i| map.inline(i));
    inlines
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
struct Mapper {
    /// Per segment: where it starts in the joined string, where in the
    /// source, and its length.
    segs: Vec<(usize, usize, usize)>,
}

impl Mapper {
    fn new(segments: &[Span]) -> Self {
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
    fn end(&self, v: usize) -> usize {
        let i = self.segs.partition_point(|&(vs, _, _)| vs < v).saturating_sub(1);
        match self.segs.get(i) {
            Some(&(vs, ss, len)) if v > vs => ss + (v - vs).min(len + 1),
            _ => self.start(v),
        }
    }

    fn span(&self, s: &Span) -> Span {
        self.start(s.start)..self.end(s.end)
    }

    fn inline(&self, i: &mut Inline) {
        i.span = self.span(&i.span);
        match &mut i.kind {
            InlineKind::Code { content, .. } | InlineKind::Math { content, .. } => *content = self.span(content),
            InlineKind::Note { content, .. } => content.iter_mut().for_each(|c| self.inline(c)),
            _ => i.children_mut().iter_mut().for_each(|c| self.inline(c)),
        }
    }
}

/// A run of `*`, `_`, `~`, `=` or `^` that may open or close a style.
#[derive(Debug)]
struct Delim {
    ch: u8,
    start: usize,
    /// What is left of it unmatched.
    len: usize,
    /// Its length as written.
    orig: usize,
    can_open: bool,
    can_close: bool,
}

#[derive(Debug)]
enum Tok {
    Node(Inline),
    Text(Span),
    Delim(Delim),
    ColorOpen { span: Span, color: Color, background: bool },
    BracketOpen { span: Span, image: bool, active: bool },
}

struct Parser<'a> {
    v: &'a str,
    toks: Vec<Tok>,
    defs: &'a LinkDefs,
}

/// Bytes that may start something other than text.
const SPECIAL: &[u8] = b"\\\n`$*_~=^{![]@";

impl Parser<'_> {
    /// Parses `v` from `i` on.
    fn run(mut self, mut i: usize) -> Vec<Inline> {
        let b = self.v.as_bytes();
        while i < b.len() {
            if url_may_start(b, i)
                && !self.in_link()
                && let Some((end, url)) = bare_url(self.v, i)
            {
                let text = Inline { kind: InlineKind::Text(self.v[i..end].to_owned()), span: i..end };
                self.node(InlineKind::Link { url, title: None, children: vec![text] }, i..end);
                i = end;
                continue;
            }
            i = match b[i] {
                b'\\' => self.backslash(i),
                b'\n' => self.newline(i),
                b'`' => self.code(i),
                b'$' => self.math(i),
                b'^' if b.get(i + 1) == Some(&b'[') => self.note(i),
                b'*' | b'_' | b'~' | b'=' | b'^' => self.delim(i),
                b'{' => self.brace(i),
                b'!' if b.get(i + 1) == Some(&b'[') => {
                    self.toks.push(Tok::BracketOpen { span: i..i + 2, image: true, active: true });
                    i + 2
                }
                b'[' => self.open_bracket(i),
                b']' => self.close_bracket(i),
                b'@' => self.reference(i),
                _ => {
                    let end = b[i + 1..].iter().position(|c| SPECIAL.contains(c)).map_or(b.len(), |p| i + 1 + p);
                    // Up to a word that may be a bare URL.
                    let end = (i + 1..end).find(|&p| url_may_start(b, p)).unwrap_or(end);
                    self.text(i..end);
                    end
                }
            };
        }
        let mut toks = self.toks;
        emphasis(&mut toks, 0, self.v);
        to_inlines(toks, self.v)
    }

    /// Whether a link's text is open here: links hold no links.
    fn in_link(&self) -> bool {
        self.toks.iter().any(|t| matches!(t, Tok::BracketOpen { image: false, active: true, .. }))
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

    /// `\` and a newline, a hard break; and punctuation, that character.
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

    /// A soft break, or a hard one after two spaces, which it takes in.
    fn newline(&mut self, i: usize) -> usize {
        let spaces = self.v[..i].bytes().rev().take_while(|&c| c == b' ').count();
        match self.toks.last_mut() {
            Some(Tok::Text(prev)) if spaces >= 2 && prev.end == i => {
                prev.end -= spaces;
                let start = prev.end;
                if prev.start == prev.end {
                    self.toks.pop();
                }
                self.node(InlineKind::HardBreak, start..i + 1);
            }
            _ => self.node(InlineKind::SoftBreak, i..i + 1),
        }
        i + 1
    }

    /// `` `code` ``, between runs of backticks as long; a space either side
    /// of the code is left out, as Markdown has it.
    fn code(&mut self, i: usize) -> usize {
        let b = self.v.as_bytes();
        let n = run_len(b, i, b'`');
        let mut j = i + n;
        while j < b.len() {
            if b[j] != b'`' {
                j += 1;
                continue;
            }
            let m = run_len(b, j, b'`');
            if m == n {
                let mut content = i + n..j;
                let raw = &self.v[content.clone()];
                if raw.len() >= 2 && raw.starts_with(' ') && raw.ends_with(' ') && !raw.trim().is_empty() {
                    content = content.start + 1..content.end - 1;
                }
                let code = self.v[content.clone()].replace('\n', " ");
                self.node(InlineKind::Code { code, content }, i..j + n);
                return j + n;
            }
            j += m;
        }
        self.text(i..i + n);
        i + n
    }

    /// `$math$`: no space inside either `$`, and no digit after the closing
    /// one, so prices stay text.
    fn math(&mut self, i: usize) -> usize {
        let b = self.v.as_bytes();
        if b.get(i + 1).is_some_and(|c| !c.is_ascii_whitespace() && *c != b'$') {
            let mut j = i + 1;
            while j < b.len() {
                match b[j] {
                    b'\\' => j += 2,
                    b'$' if !b[j - 1].is_ascii_whitespace() && !b.get(j + 1).is_some_and(u8::is_ascii_digit) => {
                        let content = i + 1..j;
                        let math = self.v[content.clone()].to_owned();
                        self.node(InlineKind::Math { math, content }, i..j + 1);
                        return j + 1;
                    }
                    _ => j += 1,
                }
            }
        }
        self.text(i..i + 1);
        i + 1
    }

    fn delim(&mut self, i: usize) -> usize {
        let b = self.v.as_bytes();
        let ch = b[i];
        let n = run_len(b, i, ch);
        // `~~strike~~`, `==highlight==`, `~sub~` and `^sup^`.
        let fits = match ch {
            b'=' => n == 2,
            b'~' => n <= 2,
            b'^' => n == 1,
            _ => true,
        };
        if !fits {
            self.text(i..i + n);
            return i + n;
        }
        let before = self.v[..i].chars().next_back().unwrap_or(' ');
        let after = self.v[i + n..].chars().next().unwrap_or(' ');
        let left = !after.is_whitespace() && (!is_punct(after) || before.is_whitespace() || is_punct(before));
        let right = !before.is_whitespace() && (!is_punct(before) || after.is_whitespace() || is_punct(after));
        let (can_open, can_close) = match ch {
            b'_' => (left && (!right || is_punct(before)), right && (!left || is_punct(after))),
            // Sub- and superscripts sit inside words.
            b'~' | b'^' if n == 1 => (!after.is_whitespace(), !before.is_whitespace()),
            _ => (left, right),
        };
        self.toks.push(Tok::Delim(Delim { ch, start: i, len: n, orig: n, can_open, can_close }));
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
        let Some(o) = self.toks.iter().rposition(|t| matches!(t, Tok::ColorOpen { .. })) else { return false };
        emphasis(&mut self.toks, o + 1, self.v);
        let children = to_inlines(self.toks.drain(o + 1..).collect(), self.v);
        let Some(Tok::ColorOpen { span, color, background }) = self.toks.pop() else { unreachable!() };
        self.node(InlineKind::Color { color, background, children }, span.start..end);
        true
    }

    /// `^[text]`, its brackets balanced (those in code don't count); text
    /// when they aren't, or it is empty.
    fn note(&mut self, i: usize) -> usize {
        let b = self.v.as_bytes();
        let mut depth = 0;
        let mut j = i + 1;
        while j < b.len() {
            match b[j] {
                b'\\' => j += 1,
                b'`' => {
                    let n = run_len(b, j, b'`');
                    let close = (j + n..b.len()).find(|&k| run_len(b, k, b'`') == n && b[k - 1] != b'`');
                    j = close.map_or(j + n, |k| k + n) - 1;
                }
                b'[' => depth += 1,
                b']' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            j += 1;
        }
        if j >= b.len() || j == i + 2 {
            self.text(i..i + 1);
            return i + 1;
        }
        let content = Parser { v: &self.v[..j], toks: Vec::new(), defs: self.defs }.run(i + 2);
        self.node(InlineKind::Note { id: String::new(), content }, i..j + 1);
        j + 1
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
        self.toks.push(Tok::BracketOpen { span: i..i + 1, image: false, active: true });
        i + 1
    }

    /// `]` closing a link or an image, if a destination or a defined label
    /// follows; else text.
    fn close_bracket(&mut self, i: usize) -> usize {
        let Some(o) = self.toks.iter().rposition(|t| matches!(t, Tok::BracketOpen { .. })) else {
            self.text(i..i + 1);
            return i + 1;
        };
        let Tok::BracketOpen { span: open, image, active } = &self.toks[o] else { unreachable!() };
        let (open, image, active) = (open.clone(), *image, *active);
        let target =
            if active { destination(self.v, i + 1).or_else(|| self.reference_link(open.end, i)) } else { None };
        let Some((url, title, mut end)) = target else {
            self.toks[o] = Tok::Text(open);
            self.text(i..i + 1);
            return i + 1;
        };
        emphasis(&mut self.toks, o + 1, self.v);
        let children = to_inlines(self.toks.drain(o + 1..).collect(), self.v);
        self.toks.pop();
        if image {
            let (attrs, id) = match attrs(self.v, end) {
                Some((pairs, id, attrs_end)) => {
                    end = attrs_end;
                    (pairs, id)
                }
                None => (Vec::new(), None),
            };
            let alt = plain_text(&children);
            self.node(InlineKind::Image { url, alt, title, attrs, id }, open.start..end);
        } else {
            for t in &mut self.toks {
                if let Tok::BracketOpen { image: false, active, .. } = t {
                    *active = false;
                }
            }
            self.node(InlineKind::Link { url, title, children }, open.start..end);
        }
        end
    }

    /// Where a reference link whose text ends at `close` points, and where
    /// it ends: `[text][label]`, `[label][]` or `[label]`.
    fn reference_link(&self, text_start: usize, close: usize) -> Option<(String, Option<String>, usize)> {
        if self.defs.is_empty() {
            return None;
        }
        let rest = &self.v[close + 1..];
        let (label, end) = match rest.strip_prefix('[').and_then(|r| r.find(']').map(|p| &r[..p])) {
            Some("") => (&self.v[text_start..close], close + 3),
            Some(l) if !l.contains('[') => (l, close + 3 + l.len()),
            _ => (&self.v[text_start..close], close + 1),
        };
        self.defs.get(&link_label(label)).map(|(url, title)| (url.clone(), title.clone(), end))
    }

    /// An email address whose `@` is at `i`, or `@label`, not inside a
    /// word, without trailing `.`, `:` or `-`.
    fn reference(&mut self, i: usize) -> usize {
        if let Some(end) = self.email(i) {
            return end;
        }
        let b = self.v.as_bytes();
        let starts_word = self.v[..i].chars().next_back().is_none_or(|c| !c.is_alphanumeric() && c != '_');
        if starts_word && b.get(i + 1).is_some_and(u8::is_ascii_alphanumeric) {
            let mut len = b[i + 1..].iter().take_while(|&&c| is_label_byte(c)).count();
            while matches!(b[i + len], b'.' | b':' | b'-') {
                len -= 1;
            }
            self.node(InlineKind::Ref(self.v[i + 1..i + 1 + len].to_owned()), i..i + 1 + len);
            return i + 1 + len;
        }
        self.text(i..i + 1);
        i + 1
    }

    /// An email address whose `@` is at `i`: a name just written as text,
    /// and a domain with a dot. Where it ends.
    fn email(&mut self, i: usize) -> Option<usize> {
        let b = self.v.as_bytes();
        let Some(Tok::Text(prev)) = self.toks.last() else { return None };
        let name =
            (prev.start..i).rev().take_while(|&p| b[p].is_ascii_alphanumeric() || b".+_-".contains(&b[p])).count();
        if prev.end != i || name == 0 || self.in_link() {
            return None;
        }
        let mut end = i + 1 + b[i + 1..].iter().take_while(|c| c.is_ascii_alphanumeric() || b"-_.".contains(c)).count();
        while b[end - 1] == b'.' {
            end -= 1;
        }
        let domain = &self.v[i + 1..end];
        if domain.split('.').count() < 2 || domain.split('.').any(str::is_empty) || domain.ends_with(['-', '_']) {
            return None;
        }
        let start = i - name;
        if let Some(Tok::Text(prev)) = self.toks.last_mut() {
            prev.end = start;
            if prev.start == prev.end {
                self.toks.pop();
            }
        }
        let address = self.v[start..end].to_owned();
        let text = Inline { kind: InlineKind::Text(address.clone()), span: start..end };
        self.node(InlineKind::Link { url: format!("mailto:{address}"), title: None, children: vec![text] }, start..end);
        Some(end)
    }
}

fn run_len(b: &[u8], i: usize, ch: u8) -> usize {
    b[i..].iter().take_while(|&&c| c == ch).count()
}

fn is_punct(c: char) -> bool {
    c.is_ascii_punctuation() || (!c.is_alphanumeric() && !c.is_whitespace())
}

/// Whether a bare URL may start at `i`: `h` or `w` starting a word.
fn url_may_start(b: &[u8], i: usize) -> bool {
    matches!(b[i] | 0x20, b'h' | b'w')
        && (i == 0 || b[i - 1].is_ascii_whitespace() || matches!(b[i - 1], b'(' | b'*' | b'_' | b'~'))
}

/// A bare URL at `i`: `https://`, `http://` or `www.` and a domain with a
/// dot, then anything up to a space or `<`, less trailing punctuation and
/// an unmatched `)`. Where it ends, and its address (`www.` on `http://`).
fn bare_url(v: &str, i: usize) -> Option<(usize, String)> {
    let rest = &v[i..];
    let starts = |p: &str| rest.get(..p.len()).is_some_and(|s| s.eq_ignore_ascii_case(p));
    let (host, prefix) = match () {
        _ if starts("https://") => (8, ""),
        _ if starts("http://") => (7, ""),
        _ if starts("www.") => (0, "http://"),
        _ => return None,
    };
    let b = rest.as_bytes();
    let domain_end = host + b[host..].iter().take_while(|c| c.is_ascii_alphanumeric() || b"-_.".contains(c)).count();
    let mut end = domain_end + b[domain_end..].iter().take_while(|c| !c.is_ascii_whitespace() && **c != b'<').count();
    loop {
        let s = &rest[..end];
        match s.as_bytes().last() {
            Some(b'?' | b'!' | b'.' | b',' | b':' | b'*' | b'_' | b'~' | b'\'' | b'"') => end -= 1,
            Some(b')') if s.matches('(').count() < s.matches(')').count() => end -= 1,
            _ => break,
        }
    }
    let domain = &rest[host..domain_end.min(end)];
    let parts: Vec<&str> = domain.split('.').collect();
    let valid = parts.len() >= 2
        && parts.iter().all(|p| !p.is_empty())
        && parts[parts.len() - 2..].iter().all(|p| !p.contains('_'));
    valid.then(|| (i + end, format!("{prefix}{}", &rest[..end])))
}

/// `(url "title")` at `i` (or `'title'`, `(title)`, `<url>`): the address,
/// the title and where it ends.
fn destination(v: &str, i: usize) -> Option<(String, Option<String>, usize)> {
    let b = v.as_bytes();
    if b.get(i) != Some(&b'(') {
        return None;
    }
    let skip_ws = |mut j: usize| {
        while b.get(j).is_some_and(|c| matches!(c, b' ' | b'\t' | b'\n')) {
            j += 1;
        }
        j
    };
    let mut j = skip_ws(i + 1);
    let url = if b.get(j) == Some(&b'<') {
        let p = v[j + 1..].find(['>', '\n']).filter(|&p| b[j + 1 + p] == b'>')?;
        let url = unescape(&v[j + 1..j + 1 + p]);
        j += p + 2;
        url
    } else {
        let start = j;
        let mut depth = 0usize;
        while j < b.len() {
            match b[j] {
                b'\\' if j + 1 < b.len() => j += 1,
                b'(' => depth += 1,
                b')' if depth == 0 => break,
                b')' => depth -= 1,
                c if c.is_ascii_whitespace() => break,
                _ => {}
            }
            j += 1;
        }
        unescape(&v[start..j])
    };
    let before = j;
    j = skip_ws(j);
    let mut title = None;
    if j > before
        && let Some(&q) = b.get(j).filter(|c| matches!(c, b'"' | b'\'' | b'('))
    {
        let close = if q == b'(' { b')' } else { q };
        let mut k = j + 1;
        while *b.get(k)? != close {
            k += if b[k] == b'\\' { 2 } else { 1 };
        }
        title = Some(unescape(&v[j + 1..k]));
        j = skip_ws(k + 1);
    }
    (b.get(j) == Some(&b')')).then(|| (url, title, j + 1))
}

/// CommonMark's "process emphasis", for `*` and `_`, extended with `~~`,
/// `==`, `~` and `^`: pairs the delimiters after `bottom` into styles.
fn emphasis(toks: &mut Vec<Tok>, bottom: usize, v: &str) {
    let mut c = bottom;
    while c < toks.len() {
        let Tok::Delim(closer) = &toks[c] else {
            c += 1;
            continue;
        };
        if !closer.can_close || closer.len == 0 {
            c += 1;
            continue;
        }
        let (ch, c_len, c_orig, c_can_open, c_start) =
            (closer.ch, closer.len, closer.orig, closer.can_open, closer.start);
        let exact = matches!(ch, b'~' | b'=' | b'^');
        let opener = (bottom..c).rev().find(|&o| match &toks[o] {
            Tok::Delim(d) if d.ch == ch && d.can_open && d.len > 0 => {
                if exact {
                    // `~` and `^` hold no spaces.
                    d.len == c_len && (d.len == 2 || !v[d.start + d.len..c_start].contains(char::is_whitespace))
                } else {
                    // The rule of three.
                    let both = d.can_close || c_can_open;
                    !(both && (d.orig + c_orig) % 3 == 0 && !(d.orig % 3 == 0 && c_orig % 3 == 0))
                }
            }
            _ => false,
        });
        let Some(o) = opener else {
            c += 1;
            continue;
        };
        let Tok::Delim(od) = &toks[o] else { unreachable!() };
        let k = if exact {
            c_len
        } else if od.len >= 2 && c_len >= 2 {
            2
        } else {
            1
        };
        let children = to_inlines(toks.drain(o + 1..c).collect(), v);
        let Tok::Delim(od) = &mut toks[o] else { unreachable!() };
        od.len -= k;
        let start = od.start + od.len;
        let opener_used = od.len == 0;
        let Tok::Delim(cd) = &mut toks[o + 1] else { unreachable!() };
        let end = cd.start + k;
        cd.start += k;
        cd.len -= k;
        let closer_used = cd.len == 0;
        let kind = match (ch, k) {
            (b'~', 1) => InlineKind::Sub(children),
            (b'~', _) => InlineKind::Strike(children),
            (b'=', _) => InlineKind::Highlight(children),
            (b'^', _) => InlineKind::Sup(children),
            (_, 1) => InlineKind::Emph(children),
            _ => InlineKind::Strong(children),
        };
        toks.insert(o + 1, Tok::Node(Inline { kind, span: start..end }));
        c = o + 2;
        if opener_used {
            toks.remove(o);
            c -= 1;
        }
        if closer_used {
            toks.remove(c);
        }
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
        parse(s, std::slice::from_ref(&(0..s.len())), &LinkDefs::new())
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
                        format!(
                            "<{}{:02x}{:02x}{:02x} {}>",
                            if *background { "bg" } else { "" },
                            color.r,
                            color.g,
                            color.b,
                            inner()
                        )
                    }
                    Link { url, title, .. } => format!(
                        "<a {url}{} {}>",
                        title.as_ref().map_or(String::new(), |t| format!(" \"{t}\"")),
                        inner()
                    ),
                    Image { url, alt, attrs, id, .. } => format!("<img {url} {alt} {attrs:?} {id:?}>"),
                    Ref(l) => format!("<ref {l}>"),
                    FootnoteRef(id) => format!("<fn {id}>"),
                    Note { content, .. } => format!("<note {}>", show(content)),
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
        assert_eq!(p("_a_ __b__ snake_case_name"), "<em a> <strong b> snake_case_name");
        assert_eq!(p("*a **b** c*"), "<em a <strong b> c>");
    }

    #[test]
    fn unmatched_markers_stay_text() {
        assert_eq!(p("a * b *c"), "a * b *c");
        assert_eq!(p("**open"), "**open");
    }

    #[test]
    fn strike_highlight_sub_and_sup() {
        assert_eq!(p("~~gone~~ ==marked== H~2~O m^2^"), "<strike gone> <mark marked> H<sub 2>O m<sup 2>");
        assert_eq!(p("~a b~ ^a b^ ===x==="), "~a b~ ^a b^ ===x===");
    }

    #[test]
    fn code_and_math() {
        assert_eq!(p("`a *b*` `` a`b `` `open"), "<code a *b*> <code a`b> `open");
        assert_eq!(p("$x^2$ costs $5 or $6"), "<math x^2> costs $5 or $6");
        assert_eq!(p("$a$5"), "$a$5");
    }

    #[test]
    fn colors() {
        assert_eq!(p("{red}a *b*{/} {bg:#ff0}c{/}"), "<ff0000 a <em b>> <bgffff00 c>");
        assert_eq!(p("{hello} {/} {red}open"), "{hello} {/} {red}open");
        assert_eq!(p("{blue}a {red}b{/} c{/}"), "<0000ff a <ff0000 b> c>");
    }

    #[test]
    fn links_and_images() {
        assert_eq!(p("[a *b*](x.rin \"T\")"), "<a x.rin \"T\" a <em b>>");
        assert_eq!(p("[a](<my file.rin>) [b](u(1))"), "<a my file.rin a> <a u(1) b>");
        assert_eq!(p("[a] [b](no"), "[a] [b](no");
        assert_eq!(
            p("![A *cat*](c.png){width=50% #fig-cat}"),
            "<img c.png A cat [(\"width\", \"50%\")] Some(\"fig-cat\")>"
        );
        assert_eq!(p("[[a](x)](y)"), "[<a x a>](y)");
    }

    #[test]
    fn reference_links() {
        let defs = LinkDefs::from([("rin site".to_owned(), ("https://rin.example".to_owned(), None))]);
        let s = "[the site][Rin  Site], [rin site][] and [Rin site]; [other]";
        assert_eq!(
            show(&parse(s, std::slice::from_ref(&(0..s.len())), &defs)),
            "<a https://rin.example the site>, <a https://rin.example rin site> and <a https://rin.example Rin site>; [other]"
        );
    }

    #[test]
    fn bare_urls() {
        assert_eq!(
            p("See https://a.org/x_(y). Or www.b.com!"),
            "See <a https://a.org/x_(y) https://a.org/x_(y)>. Or <a http://www.b.com www.b.com>!"
        );
        assert_eq!(p("http://nodot and xhttps://a.org"), "http://nodot and xhttps://a.org");
        assert_eq!(p("[see https://a.org](b)"), "<a b see https://a.org>");
    }

    #[test]
    fn references_and_footnotes() {
        assert_eq!(p("See @fig-1. [^n1] ^[A *note*]"), "See <ref fig-1>. <fn n1> <note A <em note>>");
        assert_eq!(p("^[] [^]"), "^[] [^]");
    }

    #[test]
    fn email_addresses() {
        assert_eq!(p("Mail me.you@rin.example."), "Mail <a mailto:me.you@rin.example me.you@rin.example>.");
        assert_eq!(p("a@b and a@b. and @b.c"), "a@b and a@b. and <ref b.c>");
        assert_eq!(p("[x@y.z](u)"), "<a u x@y.z>");
    }

    #[test]
    fn escapes_and_breaks() {
        assert_eq!(p("\\*a\\* \\q"), "\\*a\\* \\q");
        assert_eq!(p("a  \nb\\\nc\nd"), "a<hb>b<hb>c<sb>d");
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
        let inl = parse(src, &[2..10, 13..src.len()], &LinkDefs::new());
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
}
