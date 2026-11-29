//! Inline parsing: emphasis, code, math, color tags, links, images,
//! references, footnote references, escapes and line breaks.
//!
//! The input is a list of source ranges (one per line of a paragraph, with
//! container prefixes such as `> ` already excluded). They are joined with
//! `\n` into a virtual string for parsing, and spans are mapped back to source
//! offsets at the end.

use crate::ast::{Inline, InlineKind, Span};
use crate::color::Color;

/// Parses the inline content made of `segments` of `src`.
pub fn parse_inlines(src: &str, segments: &[Span]) -> Vec<Inline> {
    parse_inlines_with(src, segments, &LinkDefs::new())
}

/// Link reference definitions: `[label]: url "title"`, the URL and
/// title by `link_label`.
pub type LinkDefs = std::collections::HashMap<String, (String, Option<String>)>;

/// A link label as definitions and references match it: without case or
/// extra spaces.
pub fn link_label(label: &str) -> String {
    label.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// As `parse_inlines`, `[text][label]`, `[label][]` and `[label]` linking to
/// what `defs` give for their label.
pub fn parse_inlines_with(src: &str, segments: &[Span], defs: &LinkDefs) -> Vec<Inline> {
    let mapper = Mapper::new(segments);
    let text: String = {
        let mut t = String::new();
        for (i, s) in segments.iter().enumerate() {
            if i > 0 {
                t.push('\n');
            }
            t.push_str(&src[s.clone()]);
        }
        t
    };
    let mut inlines = Parser { v: &text, toks: Vec::new(), defs }.run(0);
    for i in &mut inlines {
        mapper.map_inline(i);
    }
    inlines
}

/// Maps offsets in the joined virtual string back to source offsets.
struct Mapper {
    /// (virtual start, source start, length) per segment.
    segs: Vec<(usize, usize, usize)>,
}

impl Mapper {
    fn new(segments: &[Span]) -> Self {
        let mut v = 0;
        let segs = segments
            .iter()
            .map(|s| {
                let entry = (v, s.start, s.len());
                v += s.len() + 1;
                entry
            })
            .collect();
        Self { segs }
    }

    fn map(&self, v: usize) -> usize {
        let i = self.segs.partition_point(|&(vs, _, _)| vs <= v).saturating_sub(1);
        match self.segs.get(i) {
            Some(&(vs, ss, len)) => ss + (v - vs).min(len),
            None => v,
        }
    }

    fn map_span(&self, s: &Span) -> Span {
        self.map(s.start)..self.map_end(s.end)
    }

    /// Ends map to the end of the previous segment rather than the start of
    /// the next one when they fall on a joining newline.
    fn map_end(&self, v: usize) -> usize {
        let i = self.segs.partition_point(|&(vs, _, _)| vs < v).saturating_sub(1);
        match self.segs.get(i) {
            Some(&(vs, ss, len)) if v > vs => {
                if v - vs > len {
                    // The span ends just after the joining newline, which
                    // directly follows the segment in the source.
                    ss + len + 1
                } else {
                    ss + (v - vs)
                }
            }
            _ => self.map(v),
        }
    }

    fn map_inline(&self, i: &mut Inline) {
        i.span = self.map_span(&i.span);
        match &mut i.kind {
            InlineKind::Code { content, .. } | InlineKind::Math { content, .. } => {
                *content = self.map_span(content);
            }
            InlineKind::Note { content, .. } => {
                for child in content {
                    self.map_inline(child);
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
            | InlineKind::Color { children: c, .. }
            | InlineKind::Link { children: c, .. } => {
                for child in c {
                    self.map_inline(child);
                }
            }
            _ => {}
        }
    }
}

#[derive(Debug)]
struct Delim {
    ch: u8,
    start: usize,
    len: usize,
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

/// The entity `s` starts with (`&copy;`, `&#169;`, `&#xA9;`): its length
/// and the character it names.
fn entity_at(s: &str) -> Option<(usize, String)> {
    // The longest name is 31 letters; a number has at most 7 digits.
    let end = s.as_bytes().iter().skip(1).take(33).position(|&c| c == b';')? + 2;
    let raw = &s[..end];
    if !raw[1..end - 1].bytes().all(|c| c.is_ascii_alphanumeric() || c == b'#') {
        return None;
    }
    // A number, 1–7 digits or 1–6 hex: its character, or � for 0, a
    // surrogate or one past Unicode, as CommonMark has it.
    if let Some(num) = raw[1..end - 1].strip_prefix('#') {
        let (digits, radix, max) = match num.strip_prefix(['x', 'X']) {
            Some(hex) => (hex, 16, 6),
            None => (num, 10, 7),
        };
        if digits.is_empty() || digits.len() > max {
            return None;
        }
        let n = u32::from_str_radix(digits, radix).ok()?;
        let c = char::from_u32(n).filter(|&c| c != '\0').unwrap_or('\u{FFFD}');
        return Some((end, c.to_string()));
    }
    match html_escape::decode_html_entities(raw) {
        std::borrow::Cow::Owned(text) => Some((end, text)),
        std::borrow::Cow::Borrowed(_) => None,
    }
}

/// Whether `s` starts with an entity that would show as its character.
pub(crate) fn starts_entity(s: &str) -> bool {
    entity_at(s).is_some()
}

const SPECIAL: &[u8] = b"\\\n`$*_~=^{![]<@:&";

impl<'a> Parser<'a> {
    /// Parses `v` from `i` on.
    fn run(mut self, mut i: usize) -> Vec<Inline> {
        let b = self.v.as_bytes();
        while i < b.len() {
            if url_may_start(b, i)
                && let Some((end, url)) = bare_url(self.v, i)
                && !self.toks.iter().any(|t| matches!(t, Tok::BracketOpen { image: false, active: true, .. }))
            {
                let child = Inline { kind: InlineKind::Text(self.v[i..end].to_owned()), span: i..end };
                self.node(InlineKind::Link { url, title: None, children: vec![child] }, i..end);
                i = end;
                continue;
            }
            i = match b[i] {
                b'\\' => self.backslash(i),
                b'\n' => self.newline(i),
                b'`' => self.code(i),
                b'$' => self.math(i),
                b'^' if b.get(i + 1) == Some(&b'[') => self.inline_note(i),
                b'*' | b'_' | b'~' | b'=' | b'^' => self.delim(i),
                b'{' => self.brace(i),
                b'!' if b.get(i + 1) == Some(&b'[') => {
                    self.toks.push(Tok::BracketOpen { span: i..i + 2, image: true, active: true });
                    i + 2
                }
                b'[' => self.open_bracket(i),
                b']' => self.close_bracket(i),
                b'<' => self.autolink(i),
                b'@' => self.reference(i),
                b':' => self.emoji(i),
                b'&' => self.entity(i),
                _ => {
                    let end = b[i + 1..].iter().position(|c| SPECIAL.contains(c)).map_or(b.len(), |p| i + 1 + p);
                    // Up to a word that may be a bare URL.
                    let end = (i + 1..end).find(|&p| url_may_start(b, p)).unwrap_or(end);
                    self.text(i..end);
                    end
                }
            };
        }
        let toks = std::mem::take(&mut self.toks);
        let mut toks = toks;
        process_emphasis(&mut toks, 0, self.v);
        to_inlines(toks, self.v)
    }

    fn text(&mut self, span: Span) {
        if let Some(Tok::Text(prev)) = self.toks.last_mut()
            && prev.end == span.start
        {
            prev.end = span.end;
            return;
        }
        self.toks.push(Tok::Text(span));
    }

    fn node(&mut self, kind: InlineKind, span: Span) {
        self.toks.push(Tok::Node(Inline { kind, span }));
    }

    fn backslash(&mut self, i: usize) -> usize {
        let next = self.v[i + 1..].chars().next();
        match next {
            Some('\n') => {
                self.node(InlineKind::HardBreak, i..i + 2);
                i + 2
            }
            Some(c) if c.is_ascii_punctuation() => {
                self.node(InlineKind::Escape(c), i..i + 2);
                i + 2
            }
            _ => {
                self.text(i..i + 1);
                i + 1
            }
        }
    }

    fn newline(&mut self, i: usize) -> usize {
        let spaces = self.v[..i].bytes().rev().take_while(|&c| c == b' ').count();
        if spaces >= 2
            && let Some(Tok::Text(prev)) = self.toks.last_mut()
            && prev.end == i
        {
            prev.end -= spaces;
            let start = prev.end;
            if prev.start == prev.end {
                self.toks.pop();
            }
            self.node(InlineKind::HardBreak, start..i + 1);
        } else {
            self.node(InlineKind::SoftBreak, i..i + 1);
        }
        i + 1
    }

    fn code(&mut self, i: usize) -> usize {
        let b = self.v.as_bytes();
        let n = run_len(b, i, b'`');
        let mut j = i + n;
        while j < b.len() {
            if b[j] == b'`' {
                let m = run_len(b, j, b'`');
                if m == n {
                    let mut content = i + n..j;
                    let raw = &self.v[content.clone()];
                    if raw.len() >= 2 && raw.starts_with(' ') && raw.ends_with(' ') && raw.trim() != "" {
                        content = content.start + 1..content.end - 1;
                    }
                    let code = self.v[content.clone()].replace('\n', " ");
                    self.node(InlineKind::Code { code, content }, i..j + n);
                    return j + n;
                }
                j += m;
            } else {
                j += 1;
            }
        }
        self.text(i..i + n);
        i + n
    }

    fn math(&mut self, i: usize) -> usize {
        let b = self.v.as_bytes();
        let opens = matches!(b.get(i + 1), Some(c) if !c.is_ascii_whitespace() && *c != b'$');
        if opens {
            let mut j = i + 1;
            while j < b.len() {
                match b[j] {
                    b'\\' => j += 2,
                    b'$' => {
                        let before_ok = !b[j - 1].is_ascii_whitespace();
                        let after_ok = !matches!(b.get(j + 1), Some(c) if c.is_ascii_digit());
                        if before_ok && after_ok {
                            let content = i + 1..j;
                            let math = self.v[content.clone()].to_owned();
                            self.node(InlineKind::Math { math, content }, i..j + 1);
                            return j + 1;
                        }
                        j += 1;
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
        // `~~strike~~` and `==mark==`; single `~sub~` and `^sup^`.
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
            // Sub- and superscripts hold no spaces, and sit inside words.
            b'~' | b'^' if n == 1 => (!after.is_whitespace(), !before.is_whitespace()),
            _ => (left, right),
        };
        self.toks.push(Tok::Delim(Delim { ch, start: i, len: n, orig: n, can_open, can_close }));
        i + n
    }

    /// `{color}`, `{bg:color}` and `{/}`.
    fn brace(&mut self, i: usize) -> usize {
        let rest = &self.v[i + 1..];
        let close = rest.find(['}', '\n', '{']).filter(|&p| rest.as_bytes()[p] == b'}' && p <= 64);
        if let Some(p) = close {
            let inner = &rest[..p];
            let end = i + p + 2;
            if inner == "/" {
                if self.close_color(i..end) {
                    return end;
                }
            } else {
                let (background, spec) = match inner.strip_prefix("bg:") {
                    Some(s) => (true, s),
                    None => (false, inner),
                };
                if let Some(color) = Color::parse(spec) {
                    self.toks.push(Tok::ColorOpen { span: i..end, color, background });
                    return end;
                }
            }
        }
        self.text(i..i + 1);
        i + 1
    }

    fn close_color(&mut self, close: Span) -> bool {
        let Some(o) = self.toks.iter().rposition(|t| matches!(t, Tok::ColorOpen { .. })) else {
            return false;
        };
        process_emphasis(&mut self.toks, o + 1, self.v);
        let children = to_inlines(self.toks.drain(o + 1..).collect(), self.v);
        let Some(Tok::ColorOpen { span, color, background }) = self.toks.pop() else { unreachable!() };
        self.node(InlineKind::Color { color, background, children }, span.start..close.end);
        true
    }

    /// `^[text]`, its brackets balanced; text when they aren't.
    fn inline_note(&mut self, i: usize) -> usize {
        let b = self.v.as_bytes();
        let mut depth = 0;
        let mut j = i + 1;
        while j < b.len() {
            match b[j] {
                b'\\' => j += 1,
                b'`' => {
                    // A code span's brackets don't count.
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

    fn open_bracket(&mut self, i: usize) -> usize {
        let b = self.v.as_bytes();
        if b.get(i + 1) == Some(&b'^') {
            let id_len = b[i + 2..].iter().take_while(|c| is_label_byte(**c)).count();
            if id_len > 0 && b.get(i + 2 + id_len) == Some(&b']') {
                let id = self.v[i + 2..i + 2 + id_len].to_owned();
                let end = i + 3 + id_len;
                self.node(InlineKind::FootnoteRef(id), i..end);
                return end;
            }
        }
        self.toks.push(Tok::BracketOpen { span: i..i + 1, image: false, active: true });
        i + 1
    }

    fn close_bracket(&mut self, i: usize) -> usize {
        let Some(o) = self.toks.iter().rposition(|t| matches!(t, Tok::BracketOpen { .. })) else {
            self.text(i..i + 1);
            return i + 1;
        };
        let Tok::BracketOpen { span: open, image, active } = &self.toks[o] else { unreachable!() };
        let (open, image, active) = (open.clone(), *image, *active);
        let dest =
            if active { parse_destination(self.v, i + 1).or_else(|| self.reference_link(open.end, i)) } else { None };
        let Some((url, title, mut end)) = dest else {
            // Not a link: the opener becomes literal text.
            self.toks[o] = Tok::Text(open);
            self.text(i..i + 1);
            return i + 1;
        };
        process_emphasis(&mut self.toks, o + 1, self.v);
        let children = to_inlines(self.toks.drain(o + 1..).collect(), self.v);
        self.toks.pop();
        if image {
            let (attrs, id) = match parse_attrs(self.v, end) {
                Some((attrs, id, attr_end)) => {
                    end = attr_end;
                    (attrs, id)
                }
                None => (Vec::new(), None),
            };
            let alt = crate::ast::plain_text(&children);
            self.node(InlineKind::Image { url, alt, title, attrs, id }, open.start..end);
        } else {
            // Links cannot contain links.
            for t in &mut self.toks {
                if let Tok::BracketOpen { image: false, active, .. } = t {
                    *active = false;
                }
            }
            self.node(InlineKind::Link { url, title, children }, open.start..end);
        }
        end
    }

    /// The URL and title a reference link whose text ends at `close`
    /// points to, and where it ends: `[text][label]`, `[label][]` or `[label]`.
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

    fn autolink(&mut self, i: usize) -> usize {
        // `<br>` breaks the line, as in tables, where a line can't end.
        if let Some(len) = br_tag(&self.v[i..]) {
            self.node(InlineKind::HardBreak, i..i + len);
            return i + len;
        }
        if let Some(end) = self.html_tag(i) {
            return end;
        }
        if let Some(end) = self.code_tag(i) {
            return end;
        }
        // A <span> that colors is a color, else plain.
        if let Some(end) =
            self.color_tag(i).or_else(|| self.link_tag(i)).or_else(|| self.plain_tag(i)).or_else(|| self.q_tag(i))
        {
            return end;
        }
        if let Some((len, image)) = img_tag(&self.v[i..]).or_else(|| picture_tag(&self.v[i..])) {
            self.node(image, i..i + len);
            return i + len;
        }
        if let Some(len) = self.v[i..].strip_prefix("<!--").and_then(|r| r.find("-->")) {
            // Between spaces, or first on its line, it takes the space after
            // it, so leaving it out leaves one space, not two; not one of the
            // spaces ending a line, which break it.
            let b = self.v.as_bytes();
            let mut end = i + len + 7;
            if b.get(end) == Some(&b' ')
                && !matches!(b.get(end + 1), Some(b' ' | b'\n' | b'\r'))
                && (i == 0 || matches!(b[i - 1], b' ' | b'\n'))
            {
                end += 1;
            }
            self.node(InlineKind::Comment, i..end);
            return end;
        }
        let rest = &self.v[i + 1..];
        if let Some(p) = rest.find(['>', '<', ' ', '\n']).filter(|&p| rest.as_bytes()[p] == b'>') {
            let inner = &rest[..p];
            let is_uri = inner.split_once(':').is_some_and(|(scheme, _)| {
                (2..=32).contains(&scheme.len())
                    && scheme.as_bytes()[0].is_ascii_alphabetic()
                    && scheme.bytes().all(|c| c.is_ascii_alphanumeric() || b"+.-".contains(&c))
            });
            let is_email = !is_uri && inner.contains('@') && !inner.starts_with('@') && !inner.ends_with('@');
            if is_uri || is_email {
                let content = i + 1..i + 1 + p;
                let url = if is_email { format!("mailto:{inner}") } else { inner.to_owned() };
                let child = Inline { kind: InlineKind::Text(inner.to_owned()), span: content };
                self.node(InlineKind::Link { url, title: None, children: vec![child] }, i..i + p + 2);
                return i + p + 2;
            }
        }
        self.text(i..i + 1);
        i + 1
    }

    /// `<b>…</b>` and the other HTML tags for what Markdown marks too
    /// (any case, no attributes): their content, styled the same way.
    /// `None` when `i` starts no such tag, or it isn't closed.
    fn html_tag(&mut self, i: usize) -> Option<usize> {
        let rest = &self.v[i + 1..];
        let name_len = rest.bytes().take_while(u8::is_ascii_alphabetic).count();
        if rest.as_bytes().get(name_len) != Some(&b'>') {
            return None;
        }
        let name = rest[..name_len].to_ascii_lowercase();
        let kind: fn(Vec<Inline>) -> InlineKind = match name.as_str() {
            "b" | "strong" => InlineKind::Strong,
            // Browsers set titles, terms and variables in italics.
            "i" | "em" | "cite" | "dfn" | "var" => InlineKind::Emph,
            "s" | "del" | "strike" => InlineKind::Strike,
            "mark" => InlineKind::Highlight,
            "u" | "ins" => InlineKind::Underline,
            "kbd" => InlineKind::Kbd,
            "sub" => InlineKind::Sub,
            "sup" => InlineKind::Sup,
            _ => return None,
        };
        let open_end = i + name_len + 2;
        let close = format!("</{name}>");
        // Lowercasing ASCII keeps every byte where it was.
        let close_at = open_end + self.v[open_end..].to_ascii_lowercase().find(&close)?;
        if close_at == open_end {
            return None;
        }
        let content = Parser { v: &self.v[..close_at], toks: Vec::new(), defs: self.defs }.run(open_end);
        let end = close_at + close.len();
        self.node(kind(content), i..end);
        Some(end)
    }

    /// `<span style="color: …">…</span>` (Typora colors text so) or
    /// `<font color="…">…</font>`: its content in that color, or on it as a
    /// background (`background-color`). `None` when `i` starts no such tag,
    /// it sets no color, or it isn't closed.
    fn color_tag(&mut self, i: usize) -> Option<usize> {
        let rest = &self.v[i..];
        let (tag, (open_len, attrs)) = ["span", "font"].into_iter().find_map(|t| open_tag(rest, t).map(|o| (t, o)))?;
        let (color, background) = tag_color(tag, &attrs)?;
        let (children, end) = self.tag_content(tag, i + open_len)?;
        self.node(InlineKind::Color { color, background, children }, i..end);
        Some(end)
    }

    /// `<code>…</code>`, as READMEs write code where a backtick can't go
    /// (in an HTML table), or `<tt>` or `<samp>`: code, its entities the
    /// characters they name. Holding tags of its own, it stays as written.
    fn code_tag(&mut self, i: usize) -> Option<usize> {
        let (tag, (open_len, _)) =
            ["code", "tt", "samp"].into_iter().find_map(|t| open_tag(&self.v[i..], t).map(|o| (t, o)))?;
        let close = format!("</{tag}>");
        let from = i + open_len;
        // Lowercasing ASCII keeps every byte where it was.
        let to = from + self.v[from..].to_ascii_lowercase().find(&close)?;
        let raw = &self.v[from..to];
        if raw.trim().is_empty() || raw.contains('<') {
            return None;
        }
        let code = html_escape::decode_html_entities(raw).split_whitespace().collect::<Vec<_>>().join(" ");
        self.node(InlineKind::Code { code, content: from..to }, i..to + close.len());
        Some(to + close.len())
    }

    /// `<span>`, `<small>`, `<abbr title="…">` and the other tags around
    /// text that browsers show as it is (rinee draws no title, nor
    /// smaller type): the tags hidden, the text as it is. Unclosed, the
    /// tag is text.
    fn plain_tag(&mut self, i: usize) -> Option<usize> {
        const PLAIN: [&str; 9] = ["span", "small", "big", "abbr", "font", "bdi", "bdo", "time", "data"];
        let (tag, (open_len, _)) = PLAIN.into_iter().find_map(|t| open_tag(&self.v[i..], t).map(|o| (t, o)))?;
        let close = format!("</{tag}>");
        let from = i + open_len;
        // Lowercasing ASCII keeps every byte where it was.
        let to = from + self.v[from..].to_ascii_lowercase().find(&close)?;
        let content = Parser { v: &self.v[..to], toks: Vec::new(), defs: self.defs }.run(from);
        self.node(InlineKind::Tag, i..from);
        for inline in content {
            self.node(inline.kind, inline.span);
        }
        self.node(InlineKind::Tag, to..to + close.len());
        Some(to + close.len())
    }

    /// `<q>…</q>`: what it holds, in the quotation marks a browser draws
    /// for its tags. Unclosed, the tag is text.
    fn q_tag(&mut self, i: usize) -> Option<usize> {
        let (open_len, _) = open_tag(&self.v[i..], "q")?;
        let from = i + open_len;
        // Lowercasing ASCII keeps every byte where it was.
        let to = from + self.v[from..].to_ascii_lowercase().find("</q>")?;
        let content = Parser { v: &self.v[..to], toks: Vec::new(), defs: self.defs }.run(from);
        self.node(InlineKind::Emoji("\u{201c}".to_owned()), i..from);
        for inline in content {
            self.node(inline.kind, inline.span);
        }
        self.node(InlineKind::Emoji("\u{201d}".to_owned()), to..to + 4);
        Some(to + 4)
    }

    /// `<a href="…">…</a>`, as READMEs link: a link to its `href`.
    fn link_tag(&mut self, i: usize) -> Option<usize> {
        let (open_len, attrs) = open_tag(&self.v[i..], "a")?;
        let name = attrs.iter().find(|(n, v)| (n == "name" || n == "id") && !v.trim().is_empty());
        if let Some((_, name)) = name
            && !attrs.iter().any(|(n, _)| n == "href")
        {
            // An empty anchor: a place, not a link.
            let after = i + open_len;
            let rest = self.v.as_bytes().get(after..after + 4)?;
            rest.eq_ignore_ascii_case(b"</a>").then_some(())?;
            self.node(InlineKind::Anchor(name.trim().to_owned()), i..after + 4);
            return Some(after + 4);
        }
        let title = attrs.iter().find(|(n, v)| n == "title" && !v.trim().is_empty()).map(|(_, v)| v.clone());
        let url = attrs.into_iter().find(|(n, v)| n == "href" && !v.trim().is_empty())?.1.trim().to_owned();
        let (children, end) = self.tag_content("a", i + open_len)?;
        self.node(InlineKind::Link { url, title, children }, i..end);
        Some(end)
    }

    /// The content of tag `tag` opened before `open_end`, parsed, and where
    /// its close (the one that matches, past tags of the same name inside)
    /// ends; `None` when it isn't closed, or is empty.
    fn tag_content(&self, tag: &str, open_end: usize) -> Option<(Vec<Inline>, usize)> {
        // Lowercasing ASCII keeps every byte where it was.
        let lower = self.v[open_end..].to_ascii_lowercase();
        let (open, close) = (format!("<{tag}"), format!("</{tag}>"));
        let (mut depth, mut pos) = (0, 0);
        let close_at = loop {
            let c = pos + lower[pos..].find(&close)?;
            // `<a` also starts `<abbr>`: only the tag itself counts.
            depth += lower[pos..c]
                .match_indices(&open)
                .filter(|(at, _)| {
                    lower[pos + at + open.len()..].starts_with(|ch: char| ch == '>' || ch.is_ascii_whitespace())
                })
                .count();
            if depth == 0 {
                break open_end + c;
            }
            depth -= 1;
            pos = c + close.len();
        };
        if close_at == open_end {
            return None;
        }
        let children = Parser { v: &self.v[..close_at], toks: Vec::new(), defs: self.defs }.run(open_end);
        Some((children, close_at + close.len()))
    }

    /// `:shortcode:` naming an emoji, not right after a letter or digit
    /// (`10:30:00`); else a plain colon.
    fn emoji(&mut self, i: usize) -> usize {
        let b = self.v.as_bytes();
        let len =
            b[i + 1..].iter().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'+' | b'-')).count();
        let before = self.v[..i].chars().next_back();
        if len > 0
            && b.get(i + 1 + len) == Some(&b':')
            && before.is_none_or(|c| !c.is_alphanumeric())
            && let Some(e) = emojis::get_by_shortcode(&self.v[i + 1..i + 1 + len])
        {
            self.node(InlineKind::Emoji(e.as_str().to_owned()), i..i + 2 + len);
            return i + 2 + len;
        }
        self.text(i..i + 1);
        i + 1
    }

    /// `&copy;`, `&#169;` or `&#xA9;`: the character it names, as text
    /// (the source kept to edit). Unknown names stay as written.
    fn entity(&mut self, i: usize) -> usize {
        if let Some((end, text)) = entity_at(&self.v[i..]) {
            self.node(InlineKind::Text(text), i..i + end);
            return i + end;
        }
        self.text(i..i + 1);
        i + 1
    }

    /// An email address whose `@` is at `i`, as GitHub links one: its
    /// name, just written as text, and a domain with a dot. Where it ends.
    fn email(&mut self, i: usize) -> Option<usize> {
        let b = self.v.as_bytes();
        let Some(Tok::Text(prev)) = self.toks.last() else { return None };
        let name =
            (prev.start..i).rev().take_while(|&p| b[p].is_ascii_alphanumeric() || b".+_-".contains(&b[p])).count();
        if prev.end != i
            || name == 0
            || self.toks.iter().any(|t| matches!(t, Tok::BracketOpen { image: false, active: true, .. }))
        {
            return None;
        }
        let mut end = i + 1 + b[i + 1..].iter().take_while(|c| c.is_ascii_alphanumeric() || b"-_.".contains(c)).count();
        while b[end - 1] == b'.' {
            end -= 1;
        }
        let domain = &self.v[i + 1..end];
        let parts: Vec<&str> = domain.split('.').collect();
        if parts.len() < 2 || parts.iter().any(|p| p.is_empty()) || domain.ends_with(['-', '_']) {
            return None;
        }
        let start = i - name;
        if let Some(Tok::Text(prev)) = self.toks.last_mut() {
            prev.end = start;
            if prev.start == prev.end {
                self.toks.pop();
            }
        }
        let text = self.v[start..end].to_owned();
        let child = Inline { kind: InlineKind::Text(text.clone()), span: start..end };
        self.node(InlineKind::Link { url: format!("mailto:{text}"), title: None, children: vec![child] }, start..end);
        Some(end)
    }

    fn reference(&mut self, i: usize) -> usize {
        if let Some(end) = self.email(i) {
            return end;
        }
        let before = self.v[..i].chars().next_back();
        let b = self.v.as_bytes();
        if before.is_none_or(|c| !c.is_alphanumeric() && c != '_')
            && b.get(i + 1).is_some_and(|c| c.is_ascii_alphanumeric())
        {
            let mut len = b[i + 1..].iter().take_while(|c| is_label_byte(**c)).count();
            while len > 0 && matches!(b[i + len], b'.' | b':' | b'-') {
                len -= 1;
            }
            let label = self.v[i + 1..i + 1 + len].to_owned();
            self.node(InlineKind::Ref(label), i..i + 1 + len);
            return i + 1 + len;
        }
        self.text(i..i + 1);
        i + 1
    }
}

/// `<img src="…" alt="…" width="…">` (as GitHub READMEs size pictures):
/// the image, with its `width` and `height`, and its length. Attribute
/// values may be quoted either way or bare; other attributes are skipped.
fn img_tag(s: &str) -> Option<(usize, InlineKind)> {
    let (len, attrs) = open_tag(s, "img")?;
    let get = |k: &str| attrs.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    let url = get("src").filter(|u| !u.trim().is_empty())?;
    let size = attrs
        .iter()
        .filter(|(n, v)| matches!(n.as_str(), "width" | "height") && !v.trim().is_empty())
        .map(|(n, v)| (n.clone(), v.trim().to_owned()))
        .collect();
    let (alt, title) = (get("alt").unwrap_or_default(), get("title").filter(|t| !t.trim().is_empty()));
    Some((len, InlineKind::Image { url, alt, title, attrs: size, id: None }))
}

/// `<picture>…</picture>`, as READMEs offer a dark-mode logo through its
/// `<source>`s: the image its `<img>` names, and the whole tag's length.
fn picture_tag(s: &str) -> Option<(usize, InlineKind)> {
    let (open, _) = open_tag(s, "picture")?;
    // Lowercasing ASCII keeps every byte where it was.
    let lower = s.to_ascii_lowercase();
    let close = open + lower[open..].find("</picture>")?;
    let img = open + lower[open..close].find("<img")?;
    let (_, image) = img_tag(&s[img..close])?;
    Some((close + "</picture>".len(), image))
}

/// The opening tag `<name …>` (or `<name …/>`) starting `s`, any case: its
/// length and its attributes, names lower-cased, values quoted either way
/// or bare.
pub(crate) fn open_tag(s: &str, name: &str) -> Option<(usize, Vec<(String, String)>)> {
    let b = s.as_bytes();
    let n = name.len();
    if b.len() < n + 2 || b[0] != b'<' || !b[1..=n].eq_ignore_ascii_case(name.as_bytes()) {
        return None;
    }
    if !(b[n + 1].is_ascii_whitespace() || b[n + 1] == b'>' || b[n + 1..].starts_with(b"/>")) {
        return None;
    }
    let mut attrs = Vec::new();
    let mut j = n + 1;
    loop {
        while b.get(j).is_some_and(u8::is_ascii_whitespace) {
            j += 1;
        }
        match b.get(j)? {
            b'>' => break,
            b'/' if b.get(j + 1) == Some(&b'>') => {
                j += 1;
                break;
            }
            _ => {}
        }
        let name_len =
            b[j..].iter().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b':')).count();
        if name_len == 0 {
            return None;
        }
        let name = s[j..j + name_len].to_ascii_lowercase();
        j += name_len;
        let mut value = "";
        if b.get(j) == Some(&b'=') {
            j += 1;
            match b.get(j)? {
                q @ (b'"' | b'\'') => {
                    let len = s[j + 1..].find(*q as char)?;
                    value = &s[j + 1..j + 1 + len];
                    j += len + 2;
                }
                _ => {
                    let len = b[j..]
                        .iter()
                        .take_while(|c| !c.is_ascii_whitespace() && !matches!(c, b'>' | b'"' | b'\''))
                        .count();
                    value = &s[j..j + len];
                    j += len;
                }
            }
        }
        // `&amp;` in a link's query, `&quot;` in a title: the characters.
        attrs.push((name, html_escape::decode_html_entities(value).into_owned()));
    }
    Some((j + 1, attrs))
}

/// The color a `<span style="…">` or `<font color="…">` gives its text,
/// and whether as its background; `None` when it sets none.
fn tag_color(tag: &str, attrs: &[(String, String)]) -> Option<(Color, bool)> {
    let get = |k: &str| attrs.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    if tag == "font" {
        return Color::parse(get("color")?).map(|c| (c, false));
    }
    let decls: Vec<(String, &str)> = get("style")?
        .split(';')
        .filter_map(|d| d.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim()))
        .collect();
    let find =
        |keys: &[&str]| decls.iter().find(|(k, _)| keys.contains(&k.as_str())).and_then(|(_, v)| Color::parse(v));
    find(&["color"]).map(|c| (c, false)).or_else(|| find(&["background-color", "background"]).map(|c| (c, true)))
}

/// The length of a `<br>`, `<br/>` or `<br />` (any case) starting `s`.
fn br_tag(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    if b.len() < 4 || !b[1..3].eq_ignore_ascii_case(b"br") {
        return None;
    }
    let mut j = 3;
    while b.get(j) == Some(&b' ') {
        j += 1;
    }
    if b.get(j) == Some(&b'/') {
        j += 1;
    }
    (b.get(j) == Some(&b'>')).then_some(j + 1)
}

fn run_len(b: &[u8], i: usize, ch: u8) -> usize {
    b[i..].iter().take_while(|&&c| c == ch).count()
}

fn is_punct(c: char) -> bool {
    c.is_ascii_punctuation() || (!c.is_alphanumeric() && !c.is_whitespace())
}

pub(crate) fn is_label_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || b"_-:.".contains(&c)
}

/// Whether a bare URL may start at `i`: `h` or `w` starting a word.
fn url_may_start(b: &[u8], i: usize) -> bool {
    matches!(b[i] | 0x20, b'h' | b'w')
        && (i == 0 || b[i - 1].is_ascii_whitespace() || matches!(b[i - 1], b'(' | b'*' | b'_' | b'~'))
}

/// A bare URL at `i`, as GitHub links one: `https://`, `http://` or
/// `www.` and a domain with a dot, then anything up to a space or `<`,
/// less trailing punctuation, an unmatched `)` or an entity. Where it ends
/// and what it links to (`www.` on `http://`).
fn bare_url(v: &str, i: usize) -> Option<(usize, String)> {
    let rest = &v[i..];
    let starts = |p: &str| rest.get(..p.len()).is_some_and(|s| s.eq_ignore_ascii_case(p));
    let (host, prefix) = if starts("https://") {
        (8, "")
    } else if starts("http://") {
        (7, "")
    } else if starts("www.") {
        (0, "http://")
    } else {
        return None;
    };
    let b = rest.as_bytes();
    let domain_end = host + b[host..].iter().take_while(|c| c.is_ascii_alphanumeric() || b"-_.".contains(c)).count();
    let mut end = domain_end + b[domain_end..].iter().take_while(|c| !c.is_ascii_whitespace() && **c != b'<').count();
    loop {
        let s = &rest[..end];
        match s.as_bytes().last() {
            Some(b'?' | b'!' | b'.' | b',' | b':' | b'*' | b'_' | b'~' | b'\'' | b'"') => end -= 1,
            Some(b')') if s.matches('(').count() < s.matches(')').count() => end -= 1,
            Some(b';') => match s
                .rfind('&')
                .filter(|&a| a + 2 < end && s[a + 1..end - 1].bytes().all(|c| c.is_ascii_alphanumeric()))
            {
                Some(a) => end = a,
                None => break,
            },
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

/// Parses `(url "title")` starting at `i` (or `'title'`, `(title)`);
/// returns the url, the title and the end offset.
fn parse_destination(v: &str, i: usize) -> Option<(String, Option<String>, usize)> {
    let b = v.as_bytes();
    if b.get(i) != Some(&b'(') {
        return None;
    }
    let mut j = i + 1;
    let skip_ws = |j: &mut usize| {
        while *j < b.len() && matches!(b[*j], b' ' | b'\t' | b'\n') {
            *j += 1;
        }
    };
    skip_ws(&mut j);
    let url;
    if b.get(j) == Some(&b'<') {
        let p = v[j + 1..].find(['>', '\n'])?;
        if b[j + 1 + p] != b'>' {
            return None;
        }
        url = url_text(&v[j + 1..j + 1 + p]);
        j += p + 2;
    } else {
        let start = j;
        let mut depth = 0usize;
        while j < b.len() {
            match b[j] {
                b'\\' if j + 1 < b.len() => j += 2,
                b'(' => {
                    depth += 1;
                    j += 1;
                }
                b')' if depth == 0 => break,
                b')' => {
                    depth -= 1;
                    j += 1;
                }
                c if c.is_ascii_whitespace() => break,
                _ => j += 1,
            }
        }
        url = url_text(&v[start..j]);
    }
    let before = j;
    skip_ws(&mut j);
    let mut title = None;
    if let Some(&q) = b.get(j).filter(|c| matches!(c, b'"' | b'\'' | b'('))
        && j > before
    {
        let close = if q == b'(' { b')' } else { q };
        let mut k = j + 1;
        while *b.get(k)? != close {
            k += if b[k] == b'\\' { 2 } else { 1 };
        }
        title = Some(url_text(&v[j + 1..k]));
        j = k + 1;
        skip_ws(&mut j);
    }
    (b.get(j) == Some(&b')')).then(|| (url, title, j + 1))
}

/// Parses `{#id key=value key="quoted value"}` at `i`.
type Attrs = (Vec<(String, String)>, Option<String>, usize);

pub(crate) fn parse_attrs(v: &str, i: usize) -> Option<Attrs> {
    let rest = v.get(i..)?.strip_prefix('{')?;
    let end = rest.find(['}', '\n'])?;
    if rest.as_bytes()[end] != b'}' {
        return None;
    }
    let inner = &rest[..end];
    let mut attrs = Vec::new();
    let mut id = None;
    let mut s = inner.trim_start();
    while !s.is_empty() {
        if let Some(r) = s.strip_prefix('#') {
            let len = r.bytes().take_while(|c| is_label_byte(*c)).count();
            if len == 0 {
                return None;
            }
            id = Some(r[..len].to_owned());
            s = &r[len..];
        } else {
            let eq = s.find('=')?;
            let key = &s[..eq];
            if key.is_empty() || !key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_') {
                return None;
            }
            let r = &s[eq + 1..];
            let (value, rest) = if let Some(q) = r.strip_prefix('"') {
                let p = q.find('"')?;
                (&q[..p], &q[p + 1..])
            } else {
                let p = r.find(char::is_whitespace).unwrap_or(r.len());
                (&r[..p], &r[p..])
            };
            attrs.push((key.to_owned(), value.to_owned()));
            s = rest;
        }
        if !s.is_empty() && !s.starts_with(char::is_whitespace) {
            return None;
        }
        s = s.trim_start();
    }
    Some((attrs, id, i + end + 2))
}

/// A link's address as written: its backslash escapes and entities
/// (`&amp;` in a query) the characters they stand for, `\&amp;` kept.
pub(crate) fn url_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while let Some(c) = s[i..].chars().next() {
        match c {
            '\\' if s[i + 1..].starts_with(|n: char| n.is_ascii_punctuation()) => {
                out.push(s.as_bytes()[i + 1] as char);
                i += 2;
            }
            '&' if let Some((len, text)) = entity_at(&s[i..]) => {
                out.push_str(&text);
                i += len;
            }
            _ => {
                out.push(c);
                i += c.len_utf8();
            }
        }
    }
    out
}

/// The CommonMark "process emphasis" procedure, extended with `~~`, `==`,
/// `~` and `^`.
fn process_emphasis(toks: &mut Vec<Tok>, bottom: usize, v: &str) {
    let mut c = bottom;
    while c < toks.len() {
        let (ch, c_len, c_orig, c_can_open, c_start) = match &toks[c] {
            Tok::Delim(d) if d.can_close && d.len > 0 => (d.ch, d.len, d.orig, d.can_open, d.start),
            _ => {
                c += 1;
                continue;
            }
        };
        let opener = (bottom..c).rev().find(|&o| match &toks[o] {
            Tok::Delim(d) if d.ch == ch && d.can_open && d.len > 0 => {
                if matches!(ch, b'~' | b'=' | b'^') {
                    let inside = &v[d.start + d.len..c_start];
                    return d.len == c_len && (d.len == 2 || !inside.contains(char::is_whitespace));
                }
                let odd_match =
                    (d.can_close || c_can_open) && (d.orig + c_orig) % 3 == 0 && !(d.orig % 3 == 0 && c_orig % 3 == 0);
                !odd_match
            }
            _ => false,
        });
        let Some(o) = opener else {
            c += 1;
            continue;
        };
        let Tok::Delim(od) = &toks[o] else { unreachable!() };
        let k = if matches!(ch, b'~' | b'=' | b'^') {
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
        let opener_empty = od.len == 0;
        let Tok::Delim(cd) = &mut toks[o + 1] else { unreachable!() };
        let end = cd.start + k;
        cd.start += k;
        cd.len -= k;
        let closer_empty = cd.len == 0;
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
        if opener_empty {
            toks.remove(o);
            c -= 1;
        }
        if closer_empty {
            toks.remove(c);
        }
    }
}

/// Turns leftover tokens into inlines; unmatched markers become text.
fn to_inlines(toks: Vec<Tok>, v: &str) -> Vec<Inline> {
    let mut out: Vec<Inline> = Vec::new();
    let push_text = |out: &mut Vec<Inline>, span: Span| {
        if span.is_empty() {
            return;
        }
        // Not into an entity's text, which is shorter than its source.
        if let Some(Inline { kind: InlineKind::Text(t), span: prev }) = out.last_mut()
            && prev.end == span.start
            && t.len() == prev.len()
        {
            t.push_str(&v[span.clone()]);
            prev.end = span.end;
            return;
        }
        out.push(Inline { kind: InlineKind::Text(v[span.clone()].to_owned()), span });
    };
    for t in toks {
        match t {
            Tok::Node(n) => out.push(n),
            Tok::Text(span) | Tok::ColorOpen { span, .. } | Tok::BracketOpen { span, .. } => push_text(&mut out, span),
            Tok::Delim(d) => push_text(&mut out, d.start..d.start + d.len),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use InlineKind::*;

    fn parse(s: &str) -> Vec<Inline> {
        parse_inlines(s, std::slice::from_ref(&(0..s.len())))
    }

    /// A compact rendering of the tree for assertions.
    fn show(inlines: &[Inline]) -> String {
        inlines
            .iter()
            .map(|i| match &i.kind {
                Text(t) => t.clone(),
                Escape(c) => format!("\\{c}"),
                Emoji(e) => format!("<emoji {e}>"),
                SoftBreak => "<sb>".into(),
                HardBreak => "<br>".into(),
                Code { code, .. } => format!("<code {code}>"),
                Math { math, .. } => format!("<math {math}>"),
                Emph(c) => format!("<em {}>", show(c)),
                Strong(c) => format!("<strong {}>", show(c)),
                Strike(c) => format!("<del {}>", show(c)),
                Highlight(c) => format!("<mark {}>", show(c)),
                Underline(c) => format!("<u {}>", show(c)),
                Kbd(c) => format!("<kbd {}>", show(c)),
                Comment => "<!>".to_owned(),
                Anchor(n) => format!("<anchor {n}>"),
                Tag => String::new(),
                Sub(c) => format!("<sub {}>", show(c)),
                Sup(c) => format!("<sup {}>", show(c)),
                InlineKind::Color { color, background, children } => {
                    format!("<{} {} {}>", if *background { "bg" } else { "fg" }, color.to_hex(), show(children))
                }
                Link { url, title, children } => {
                    let title = title.as_ref().map(|t| format!(" \"{t}\"")).unwrap_or_default();
                    format!("<a {url}{title} {}>", show(children))
                }
                Image { url, alt, title, attrs, id } => {
                    let title = title.as_ref().map(|t| format!(" \"{t}\"")).unwrap_or_default();
                    format!("<img {url}{title} {alt} {attrs:?} {id:?}>")
                }
                Ref(l) => format!("<ref {l}>"),
                FootnoteRef(id) => format!("<fn {id}>"),
                Note { id, content } => format!("<note {id} {}>", show(content)),
            })
            .collect()
    }

    #[test]
    fn plain_text() {
        assert_eq!(show(&parse("hello world")), "hello world");
    }

    #[test]
    fn emphasis_and_strong() {
        assert_eq!(show(&parse("a *b* **c** d")), "a <em b> <strong c> d");
        assert_eq!(show(&parse("_a_ __b__")), "<em a> <strong b>");
        assert_eq!(show(&parse("***x***")), "<em <strong x>>");
        assert_eq!(show(&parse("**a *b* c**")), "<strong a <em b> c>");
    }

    #[test]
    fn unmatched_delimiters_stay_text() {
        assert_eq!(show(&parse("a * b")), "a * b");
        assert_eq!(show(&parse("**a")), "**a");
        assert_eq!(show(&parse("2*3*4")), "2<em 3>4");
    }

    #[test]
    fn intraword_underscore_is_literal() {
        assert_eq!(show(&parse("snake_case_name")), "snake_case_name");
    }

    #[test]
    fn strike_and_highlight() {
        assert_eq!(show(&parse("~~gone~~ ==hot==")), "<del gone> <mark hot>");
        assert_eq!(show(&parse("a == b")), "a == b");
        assert_eq!(show(&parse("~~a~")), "~~a~");
    }

    #[test]
    fn br_tags_break_lines() {
        assert_eq!(show(&parse("a<br>b<BR/>c<br />d")), "a<br>b<br>c<br>d");
        assert_eq!(show(&parse("a<brx> <b>")), "a<brx> <b>");
    }

    #[test]
    fn inline_notes() {
        assert_eq!(show(&parse("A^[note *with* [a link](u)] b")), "A<note  note <em with> <a u a link>> b");
        assert_eq!(show(&parse("^[`]` and \\]] x")), "<note  <code ]> and \\]> x");
        // Unclosed or empty, it stays text; ^[ isn't a superscript either.
        assert_eq!(show(&parse("a^[open b")), "a^[open b");
        assert_eq!(show(&parse("a^[] b")), "a^[] b");
        let doc = crate::block::parse("> One^[a\n> b] two^[c]");
        let crate::ast::BlockKind::Quote(q) = &doc.blocks[0].kind else { panic!() };
        let crate::ast::BlockKind::Paragraph(p) = &q[0].kind else { panic!() };
        assert_eq!(show(p), "One<note ^1 a<sb>b> two<note ^2 c>");
    }

    #[test]
    fn subscript_and_superscript() {
        assert_eq!(show(&parse("H~2~O and E = mc^2^")), "H<sub 2>O and E = mc<sup 2>");
        assert_eq!(show(&parse("~x~ ^*y*^")), "<sub x> <sup <em y>>");
        assert_eq!(show(&parse("~~gone~~ and ~sub~")), "<del gone> and <sub sub>");
        // No spaces inside, nothing empty, and lone markers stay text.
        assert_eq!(show(&parse("about ~5 to ~10 min")), "about ~5 to ~10 min");
        assert_eq!(show(&parse("a ~b c~ d ^e f^")), "a ~b c~ d ^e f^");
        assert_eq!(show(&parse("2^n and x^^y")), "2^n and x^^y");
        assert_eq!(show(&parse("note[^1] here^")), "note<fn 1> here^");
        assert_eq!(show(&parse("`a^b^` $x^2^y$")), "<code a^b^> <math x^2^y>");
    }

    #[test]
    fn code_spans() {
        assert_eq!(show(&parse("use `a*b*c` here")), "use <code a*b*c> here");
        assert_eq!(show(&parse("`` a`b ``")), "<code a`b>");
        assert_eq!(show(&parse("`open")), "`open");
    }

    #[test]
    fn inline_math() {
        assert_eq!(show(&parse("so $x^2 + 1$ holds")), "so <math x^2 + 1> holds");
        assert_eq!(show(&parse("costs $5 and $6")), "costs $5 and $6");
        assert_eq!(show(&parse("$a*b*c$")), "<math a*b*c>");
    }

    #[test]
    fn comments_in_text() {
        assert_eq!(show(&parse("a <!-- note *x* --> b<!---->c")), "a <!>b<!>c");
        assert_eq!(show(&parse("<!-- x --> a <!-- y -->")), "<!>a <!>");
        assert_eq!(show(&parse("a<!-- x --> b")), "a<!> b");
        assert_eq!(show(&parse("a <!-- open")), "a <!-- open");
        assert_eq!(show(&parse("`<!-- x -->`")), "<code <!-- x -->>");
        // The spaces ending a line belong to its break, not to the comment
        // before them: the two once overlapped, and drawing them crashed.
        let src = "|\n<!---->  \n)";
        let doc = crate::block::parse(src);
        let crate::ast::BlockKind::Paragraph(inlines) = &doc.blocks[0].kind else { panic!() };
        assert!(inlines.windows(2).all(|w| w[0].span.end <= w[1].span.start), "{inlines:?}");
        for caret in 0..=src.len() {
            crate::html::render(src, &doc, caret..caret, &crate::html::NoResources);
        }
    }

    #[test]
    fn html_tags_style_their_text() {
        // An empty anchor is a place; one with text or a link stays as is.
        assert_eq!(show(&parse("<a name=\"top\"></a>Hi")), "<anchor top>Hi");
        assert_eq!(show(&parse("<A ID='x'></A>")), "<anchor x>");
        assert_eq!(show(&parse("<a name=\"top\">")), "<a name=\"top\">");
        assert_eq!(
            show(&parse(
                "<b>bold</b>, <EM>it *x*</EM>, <del>gone</del>, <mark>hi</mark>, H<sub>2</sub>O, x<sup>2</sup>"
            )),
            "<strong bold>, <em it <em x>>, <del gone>, <mark hi>, H<sub 2>O, x<sup 2>"
        );
        // Unclosed, empty, unknown or with attributes: text.
        assert_eq!(show(&parse("a <b>open")), "a <b>open");
        assert_eq!(show(&parse("<b></b> <b class=y>z</b>")), "<b></b> <b class=y>z</b>");
        assert_eq!(show(&parse("Press <kbd>Ctrl</kbd>+<KBD>S</KBD>")), "Press <kbd Ctrl>+<kbd S>");
        assert_eq!(show(&parse("<u>under</u> and <ins>*new*</ins>")), "<u under> and <u <em new>>");
        assert_eq!(show(&parse("`<b>x</b>` <https://a.org>")), "<code <b>x</b>> <a https://a.org https://a.org>");
    }

    #[test]
    fn colored_spans_and_fonts() {
        let colors = |src: &str| {
            let doc = crate::block::parse(src);
            let crate::ast::BlockKind::Paragraph(inlines) = &doc.blocks[0].kind else { panic!() };
            inlines
                .iter()
                .filter_map(|i| match &i.kind {
                    InlineKind::Color { color, background, children } => {
                        Some((color.to_hex(), *background, children.len(), i.span.clone()))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let src = r#"A <span style="color:red">red *word*</span> and <SPAN style='font-weight:bold; Background-Color: #ff0'>marked</SPAN>."#;
        assert_eq!(colors(src), [("#ff0000".to_owned(), false, 2, 2..43), ("#ffff00".to_owned(), true, 1, 48..116)]);
        // Nested spans close in order; `<font color>` too.
        let nested = r#"<span style="color: blue">a <span>b</span> c</span>!"#;
        assert_eq!(colors(nested)[0].3, 0..nested.len() - 1);
        assert_eq!(colors(r#"<font color="green">old</font>"#)[0].0, "#008000");
        // No color, an unknown one, or unclosed: text.
        for text in
            [r#"<span class="x">a</span>"#, r#"<span style="color: nope">a</span>"#, r#"<span style="color:red">a"#]
        {
            assert!(colors(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn anchor_tags_are_links() {
        assert_eq!(
            show(&parse(r#"See <a href="https://a.org/x">the *docs*</a> or <A HREF='#intro'>intro</A>."#)),
            "See <a https://a.org/x the <em docs>> or <a #intro intro>."
        );
        // No address, or unclosed: text.
        for text in [r#"<a name="x">here</a>"#, r#"<a href="u">open"#, r#"<abbr title="t">x"#] {
            assert_eq!(show(&parse(text)), text);
        }
    }

    #[test]
    fn img_tags_are_images() {
        // A <picture>: its <img>, over every line it takes.
        let pic = "<picture>\n  <source media=\"(prefers-color-scheme: dark)\" srcset=\"d.png\">\n  <img alt=\"Logo\" src=\"l.png\">\n</picture>";
        let p = parse(pic);
        assert_eq!((p.len(), p[0].span.clone()), (1, 0..pic.len()));
        assert!(matches!(&p[0].kind, Image { url, alt, .. } if url == "l.png" && alt == "Logo"), "{p:?}");
        assert_eq!(
            show(&parse("<picture><source srcset=\"d.png\"></picture>")),
            "<picture><source srcset=\"d.png\"></picture>"
        );
        assert_eq!(
            show(&parse(
                r#"See <img src="a b.png" alt='Logo' width=300 class="x"> and <IMG SRC=c.png height="2cm"/>."#
            )),
            r#"See <img a b.png Logo [("width", "300")] None> and <img c.png  [("height", "2cm")] None>."#
        );
        // Without a source, unclosed, or another tag: text.
        for text in [r#"<img alt="x">"#, r#"<img src="a.png""#, "<imgs src=a.png>", r#"<img src="a.png>"#] {
            assert_eq!(show(&parse(text)), text);
        }
        // Alone in a paragraph it is a figure, as `![…](…)` is.
        let doc = crate::block::parse(r#"<img src="chart.png" alt="Sales">"#);
        assert!(matches!(&doc.blocks[0].kind, crate::ast::BlockKind::Figure { .. }));
    }

    #[test]
    fn emoji_shortcodes() {
        assert_eq!(show(&parse("Done :tada: and :+1:!")), "Done <emoji 🎉> and <emoji 👍>!");
        assert_eq!(show(&parse("(:smile:)")), "(<emoji 😄>)");
        // Unknown codes, times and words stay text.
        assert_eq!(show(&parse("a :nope: b")), "a :nope: b");
        assert_eq!(show(&parse("at 10:30:00 or x:tada:")), "at 10:30:00 or x:tada:");
        assert_eq!(show(&parse("`:tada:`")), "<code :tada:>");
        assert_eq!(show(&parse("Note: see :")), "Note: see :");
    }

    #[test]
    fn entities_are_characters() {
        let src = "a&nbsp;b &copy; &#169;&#xA9; &lt;3 &amp;lt;";
        assert_eq!(show(&parse(src)), "a\u{a0}b © ©© <3 &lt;");
        // Each covers its source, to edit as written.
        assert_eq!(parse("&nbsp;")[0].span, 0..6);
        // Each its own, not run into the text after it, to draw as its character.
        let spans: Vec<_> = parse("a&copy;b").into_iter().map(|i| i.span).collect();
        assert_eq!(spans, [0..1, 1..7, 7..8]);
        // Unknown, unended or spaced: as written; in code: as written.
        for src in ["&bogus; AT&T & amp; &nbsp", "&a b;", "&#xZZ;", "&#12345678; &#; &#x;"] {
            assert_eq!(show(&parse(src)), src);
        }
        // A number for no character: �.
        assert_eq!(show(&parse("&#0; &#xD800; &#x110000; &#1234;")), "\u{FFFD} \u{FFFD} \u{FFFD} Ӓ");
        assert_eq!(show(&parse("`&amp;`")), "<code &amp;>");
    }

    #[test]
    fn attribute_entities_are_characters() {
        let (_, attrs) = open_tag("<a href=\"/?a=1&amp;b=2\" title='T&amp;C &quot;x&quot;' alt=a&lt;b>", "a").unwrap();
        assert_eq!(attrs[0].1, "/?a=1&b=2");
        assert_eq!(attrs[1].1, "T&C \"x\"");
        assert_eq!(attrs[2].1, "a<b");
        assert_eq!(show(&parse("<a href=\"/?a=1&amp;b=2\">x</a>")), "<a /?a=1&b=2 x>");
    }

    #[test]
    fn link_addresses_read_escapes_and_entities() {
        assert_eq!(url_text("/?a=1&amp;b=2"), "/?a=1&b=2");
        assert_eq!(url_text(r"a\&amp;b\)c&bogus;é"), "a&amp;b)c&bogus;é");
        assert_eq!(show(&parse("[x](/q?a=1&amp;b=2) [y](<a b&amp;c>)")), "<a /q?a=1&b=2 x> <a a b&c y>");
    }

    #[test]
    fn code_tags_are_code() {
        assert_eq!(show(&parse("Run <code>cargo  test</code>!")), "Run <code cargo test>!");
        assert_eq!(show(&parse("<CODE class=\"x\">&lt;div&gt; *a*</CODE>")), "<code <div> *a*>");
        let src = "a <code>x</code> b";
        assert_eq!(parse(src)[1].span, 2..src.len() - 2);
        assert_eq!(show(&parse("<tt>a</tt> <SAMP>b</SAMP>")), "<code a> <code b>");
        assert_eq!(show(&parse("<cite>Dune</cite>, <dfn>x</dfn>, <var>n</var>")), "<em Dune>, <em x>, <em n>");
        // Empty, unclosed or holding tags: as written.
        for src in ["<code></code>", "<code>x", "<code><b>x</b></code>", "<tt>x</code>"] {
            assert!(!show(&parse(src)).contains("<code "), "{src}");
        }
    }

    #[test]
    fn plain_tags_hide() {
        let src = "<abbr title=\"HyperText\">HTML</abbr> is <small>*fine*</small> <span>ok</span>";
        let inlines = parse(src);
        assert_eq!(crate::ast::plain_text(&inlines), "HTML is fine ok");
        assert!(matches!(inlines[0].kind, InlineKind::Tag) && inlines[0].span == (0..24));
        assert!(inlines.iter().any(|i| matches!(i.kind, InlineKind::Emph(_))));
        // A colored span stays a color; unclosed, a tag is text.
        assert!(matches!(parse("<span style=\"color:red\">r</span>")[0].kind, InlineKind::Color { .. }));
        assert_eq!(crate::ast::plain_text(&parse("<small>x")), "<small>x");
    }

    #[test]
    fn q_tags_are_quoted() {
        assert_eq!(show(&parse("He said <q>go *now*</q>.")), "He said <emoji “>go <em now><emoji ”>.");
        assert_eq!(show(&parse("<Q cite=\"u\">x</Q>")), "<emoji “>x<emoji ”>");
        // Unclosed, or a longer name: text.
        assert_eq!(show(&parse("<q>x")), "<q>x");
        assert!(!show(&parse("<quote>x</quote>")).contains("emoji"));
    }

    #[test]
    fn color_tags() {
        assert_eq!(show(&parse("{red}hi{/}")), "<fg #ff0000 hi>");
        assert_eq!(show(&parse("{#e33}a{/}")), "<fg #ee3333 a>");
        assert_eq!(show(&parse("{bg:yellow}a{/}")), "<bg #ffff00 a>");
        assert_eq!(show(&parse("{rgb(1, 2, 3)}a{/}")), "<fg #010203 a>");
        assert_eq!(show(&parse("{blue}out {red}in{/} out{/}")), "<fg #0000ff out <fg #ff0000 in> out>");
        assert_eq!(show(&parse("{red}**b**{/}")), "<fg #ff0000 <strong b>>");
    }

    #[test]
    fn non_color_braces_are_text() {
        assert_eq!(show(&parse("{hello} world")), "{hello} world");
        assert_eq!(show(&parse("{red} never closed")), "{red} never closed");
        assert_eq!(show(&parse("stray {/}")), "stray {/}");
        assert_eq!(show(&parse("\\{red}x{/}")), "\\{red}x{/}");
    }

    #[test]
    fn links_and_images() {
        assert_eq!(show(&parse("[a *b*](http://x.y)")), "<a http://x.y a <em b>>");
        assert_eq!(show(&parse("[t](<a b> \"title\")")), "<a a b \"title\" t>");
        // Titles in single quotes or parentheses, escapes and entities read.
        assert_eq!(show(&parse("[t](u 'it\\'s')")), "<a u \"it's\" t>");
        assert_eq!(show(&parse("[t](u (A &amp; B))")), "<a u \"A & B\" t>");
        // A quote right after the URL is part of it.
        assert_eq!(show(&parse("[t](u\"x\")")), "<a u\"x\" t>");
        assert_eq!(show(&parse("<a href=\"u\" title=\"T\">t</a>")), "<a u \"T\" t>");
        assert_eq!(show(&parse("[not a link]")), "[not a link]");
        assert_eq!(
            show(&parse("![Speed](img/s.png){width=60% #fig-speed}")),
            "<img img/s.png Speed [(\"width\", \"60%\")] Some(\"fig-speed\")>"
        );
        assert_eq!(show(&parse("![P](p.png 'A pic')")), "<img p.png \"A pic\" P [] None>");
        assert_eq!(show(&parse("<img src=\"p.png\" title=\"T\">")), "<img p.png \"T\"  [] None>");
        assert_eq!(show(&parse("<https://a.b>")), "<a https://a.b https://a.b>");
        // Bare URLs, as GitHub links them.
        assert_eq!(
            show(&parse("See https://x.org/a_b?q=1, www.y.com. (http://z.io/w(1)) or *https://e.io*!")),
            "See <a https://x.org/a_b?q=1 https://x.org/a_b?q=1>, <a http://www.y.com www.y.com>. \
             (<a http://z.io/w(1) http://z.io/w(1)>) or <em <a https://e.io https://e.io>>!"
        );
        assert_eq!(show(&parse("go https://a.b/c&amp; now")), "go <a https://a.b/c https://a.b/c>& now");
        // Not one: in a word, without a dot, with `_` near its end, or in a link.
        for src in ["xhttps://a.b", "https://localhost", "www.a_b.c_d", "http://"] {
            assert_eq!(show(&parse(src)), src);
        }
        assert_eq!(show(&parse("[https://a.b](u)")), "<a u https://a.b>");
        // Email addresses too; `@label` stays a reference.
        assert_eq!(
            show(&parse("Mail me.x+y@a-b.co.uk. See @fig-x.")),
            "Mail <a mailto:me.x+y@a-b.co.uk me.x+y@a-b.co.uk>. See <ref fig-x>."
        );
        for src in ["a@b", "a@b.c-", "@x.io", "[a@b.c]"] {
            assert!(!show(&parse(src)).contains("mailto"), "{src}");
        }
        assert_eq!(show(&parse("`https://a.b`")), "<code https://a.b>");
        assert_eq!(show(&parse("<me@x.io>")), "<a mailto:me@x.io me@x.io>");
    }

    #[test]
    fn references_and_footnotes() {
        assert_eq!(show(&parse("see @tbl-speed.")), "see <ref tbl-speed>.");
        // An address is a link, not a reference.
        assert_eq!(show(&parse("mail a@b.c")), "mail <a mailto:a@b.c a@b.c>");
        assert_eq!(show(&parse("claim[^1] here")), "claim<fn 1> here");
    }

    #[test]
    fn escapes_and_breaks() {
        assert_eq!(show(&parse("\\*no\\*")), "\\*no\\*");
        assert_eq!(show(&parse("a\nb")), "a<sb>b");
        assert_eq!(show(&parse("a  \nb")), "a<br>b");
        assert_eq!(show(&parse("a\\\nb")), "a<br>b");
    }

    #[test]
    fn spans_cover_source() {
        let src = "a **b** c";
        let inl = parse(src);
        assert_eq!(inl[1].span, 2..7);
        assert_eq!(inl[1].children()[0].span, 4..5);
    }

    #[test]
    fn spans_map_across_segments() {
        // Two quote lines: "> *a" and "> b*"
        let src = "> *a\n> b*";
        let inl = parse_inlines(src, &[2..4, 7..9]);
        assert_eq!(show(&inl), "<em a<sb>b>");
        assert_eq!(inl[0].span, 2..9);
        let kids = inl[0].children();
        assert_eq!(kids[0].span, 3..4);
        assert_eq!(kids[1].span, 4..5);
        assert_eq!(kids[2].span, 7..8);
    }
}
