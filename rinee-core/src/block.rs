//! Block parsing: front matter, headings, paragraphs, figures, code and math
//! blocks, quotes, lists, tables, containers, footnote definitions and
//! thematic breaks.
//!
//! The parser works on lines. Container blocks (quotes, list items) strip
//! their prefixes and parse the remaining lines recursively; every line keeps
//! the source offset of its first byte so spans always point into the
//! original text.

use crate::ast::*;
use crate::inline::{LinkDefs, is_label_byte, link_label, parse_attrs, parse_inlines_with};

/// Parses a whole document. Line endings must be `\n`.
pub fn parse(src: &str) -> Document {
    let lines = split_lines(src);
    let (front_matter, first) = front_matter(src, &lines);
    let defs = link_defs(&lines[first..]);
    let mut blocks = BlockParser { src, defs: &defs }.blocks(&lines[first..]);
    number_notes(&mut blocks, &mut 0);
    Document { front_matter, blocks }
}

/// Gives each `^[…]` note its id, `^1`, `^2`, … in the order they stand.
fn number_notes(blocks: &mut [Block], n: &mut usize) {
    for b in blocks {
        match &mut b.kind {
            BlockKind::Paragraph(i) | BlockKind::Heading { content: i, .. } => number_inline_notes(i, n),
            BlockKind::Figure { image, .. } => number_inline_notes(std::slice::from_mut(image), n),
            BlockKind::Quote(bs)
            | BlockKind::FootnoteDef { blocks: bs, .. }
            | BlockKind::Aligned { blocks: bs, .. } => number_notes(bs, n),
            BlockKind::Container { title, blocks: bs, .. } => {
                number_inline_notes(title, n);
                number_notes(bs, n);
            }
            BlockKind::List(l) => l.items.iter_mut().for_each(|it| number_notes(&mut it.blocks, n)),
            BlockKind::DefList(items) => {
                for it in items {
                    number_notes(std::slice::from_mut(&mut it.term), n);
                    it.defs.iter_mut().for_each(|d| number_notes(&mut d.blocks, n));
                }
            }
            BlockKind::Table(t) => {
                for cell in t.header.iter_mut().chain(t.rows.iter_mut().flatten()) {
                    number_inline_notes(&mut cell.content, n);
                }
                if let Some(caption) = &mut t.caption {
                    number_inline_notes(caption, n);
                }
            }
            _ => {}
        }
    }
}

fn number_inline_notes(inlines: &mut [Inline], n: &mut usize) {
    for i in inlines {
        if let InlineKind::Note { id, content } = &mut i.kind {
            *n += 1;
            *id = format!("^{n}");
            number_inline_notes(content, n);
        } else {
            number_inline_notes(i.children_mut(), n);
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Line<'a> {
    /// Source offset of `text`.
    start: usize,
    text: &'a str,
}

impl<'a> Line<'a> {
    fn end(&self) -> usize {
        self.start + self.text.len()
    }

    fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }

    /// Indentation in columns (tabs count as 4).
    fn indent(&self) -> usize {
        let mut col = 0;
        for c in self.text.chars() {
            match c {
                ' ' => col += 1,
                '\t' => col += 4 - col % 4,
                _ => break,
            }
        }
        col
    }

    /// Drops up to `cols` columns of indentation.
    fn dedent(&self, cols: usize) -> Line<'a> {
        let mut col = 0;
        let mut bytes = 0;
        for c in self.text.chars() {
            if col >= cols {
                break;
            }
            match c {
                ' ' => col += 1,
                '\t' => col += 4 - col % 4,
                _ => break,
            }
            bytes += 1;
        }
        self.skip(bytes)
    }

    fn skip(&self, bytes: usize) -> Line<'a> {
        Line { start: self.start + bytes, text: &self.text[bytes..] }
    }

    /// The line without leading whitespace, if indented at most 3 columns.
    fn block_start(&self) -> Option<Line<'a>> {
        (self.indent() <= 3).then(|| self.dedent(3))
    }

    /// The span of the text with surrounding whitespace removed.
    fn trimmed_span(&self) -> Span {
        let lead = self.text.len() - self.text.trim_start().len();
        let trail = self.text.len() - self.text.trim_end().len();
        let start = self.start + lead;
        start..(self.end() - trail).max(start)
    }
}

fn split_lines(src: &str) -> Vec<Line<'_>> {
    let mut lines = Vec::new();
    let mut start = 0;
    for text in src.split('\n') {
        lines.push(Line { start, text });
        start += text.len() + 1;
    }
    lines
}

fn front_matter(src: &str, lines: &[Line]) -> (Option<FrontMatter>, usize) {
    if lines.first().is_none_or(|l| l.text.trim_end() != "---") {
        return (None, 0);
    }
    let Some(close) = lines.iter().skip(1).position(|l| matches!(l.text.trim_end(), "---" | "...")) else {
        return (None, 0);
    };
    let close = close + 1;
    let mut entries = Vec::new();
    for l in &lines[1..close] {
        if let Some((k, v)) = l.text.split_once(':') {
            let key = k.trim();
            if !key.is_empty() && !key.starts_with('#') {
                let v = v.trim();
                let v = v
                    .strip_prefix('"')
                    .and_then(|v| v.strip_suffix('"'))
                    .or_else(|| v.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
                    .unwrap_or(v);
                entries.push((key.to_owned(), v.to_owned()));
            }
        }
    }
    let span = 0..lines[close].end().min(src.len());
    (Some(FrontMatter { span, entries }), close + 1)
}

struct BlockParser<'a> {
    src: &'a str,
    defs: &'a LinkDefs,
}

/// The document's link reference definitions, the first for each label:
/// lines `[label]: url` not inside code and not continuing a paragraph.
fn link_defs(lines: &[Line]) -> LinkDefs {
    let mut defs = LinkDefs::new();
    let mut fenced: Option<(char, usize)> = None;
    let mut may_start = true;
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        i += 1;
        let t = line.text.trim_start();
        if let Some((ch, n)) = fence(t) {
            fenced = match fenced {
                Some((c, m)) if c == ch && n >= m && t.trim_end().bytes().all(|b| b == ch as u8) => None,
                None => Some((ch, n)),
                open => open,
            };
            may_start = fenced.is_none();
            continue;
        }
        if fenced.is_some() {
            continue;
        }
        match link_def_at(lines, i - 1) {
            Some((label, url, title, used)) if may_start => {
                defs.entry(label).or_insert((url, title));
                i += used - 1;
            }
            // Not after a paragraph's text; after a heading or a rule, yes.
            _ => may_start = line.is_blank() || atx_heading_line(line) || thematic_break(line).is_some(),
        }
    }
    defs
}

/// Whether `line` is a `#` heading.
fn atx_heading_line(line: Line) -> bool {
    line.block_start().is_some_and(|l| {
        let n = l.text.bytes().take_while(|&c| c == b'#').count();
        (1..=6).contains(&n) && (l.text.len() == n || l.text[n..].starts_with([' ', '\t']))
    })
}

/// The definition at line `i`, its title on the next line if not on its
/// own (as CommonMark allows): label, URL, title and the lines it takes.
fn link_def_at(lines: &[Line], i: usize) -> Option<(String, String, Option<String>, usize)> {
    let (label, url, title, used) = link_def(lines[i], lines.get(i + 1).copied())?;
    let next = || {
        // Indented as much as it likes, as the definition goes on.
        let t = lines.get(i + used)?.text.trim();
        let quoted = |o: char, c: char| t.len() >= 2 && t.starts_with(o) && t.ends_with(c);
        (quoted('"', '"') || quoted('\'', '\'') || quoted('(', ')'))
            .then(|| crate::inline::url_text(&t[1..t.len() - 1]))
    };
    match title {
        None if let Some(t) = next() => Some((label, url, Some(t), used + 1)),
        title => Some((label, url, title, used)),
    }
}

/// `[label]: url`, optionally with a quoted title, the URL on the `next`
/// line if none follows the colon: the label as references match it, the
/// URL, the title and the lines it takes.
fn link_def(line: Line, next: Option<Line>) -> Option<(String, String, Option<String>, usize)> {
    let t = line.block_start()?.text;
    let rest = t.strip_prefix('[').filter(|r| !r.starts_with('^'))?;
    let close = rest.find(']')?;
    let label = &rest[..close];
    let mut after = rest[close + 1..].strip_prefix(':')?.trim();
    let mut used = 1;
    if after.is_empty() {
        after = next?.text.trim();
        used = 2;
    }
    if label.trim().is_empty() || label.contains('[') || after.is_empty() {
        return None;
    }
    // `<…>` may hold spaces.
    let (url, title) = match after.strip_prefix('<').and_then(|a| a.split_once('>')) {
        Some((url, title)) => (url, title),
        None => after.split_once(char::is_whitespace).unwrap_or((after, "")),
    };
    let title = title.trim();
    let quoted = |o: char, c: char| title.len() >= 2 && title.starts_with(o) && title.ends_with(c);
    if !(title.is_empty() || quoted('"', '"') || quoted('\'', '\'') || quoted('(', ')')) {
        return None;
    }
    let title = (!title.is_empty()).then(|| crate::inline::url_text(&title[1..title.len() - 1]));
    Some((link_label(label), crate::inline::url_text(url), title, used))
}

impl<'a> BlockParser<'a> {
    fn blocks(&self, lines: &[Line<'a>]) -> Vec<Block> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < lines.len() {
            if lines[i].is_blank() {
                i += 1;
                continue;
            }
            let (block, next) = self.block(lines, i);
            out.push(block);
            i = next.max(i + 1);
        }
        out
    }

    fn block(&self, lines: &[Line<'a>], i: usize) -> (Block, usize) {
        self.indented_code(lines, i)
            .or_else(|| self.fenced_code(lines, i))
            .or_else(|| self.math_block(lines, i))
            .or_else(|| self.container(lines, i))
            .or_else(|| self.details(lines, i))
            .or_else(|| self.aligned(lines, i))
            .or_else(|| self.html_table(lines, i))
            .or_else(|| self.html_pre(lines, i))
            .or_else(|| self.html_list(lines, i))
            .or_else(|| self.html_definitions(lines, i))
            .or_else(|| self.heading(lines[i]).map(|b| (b, i + 1)))
            .or_else(|| self.html_heading(lines[i]).map(|b| (b, i + 1)))
            .or_else(|| thematic_break(lines[i]).map(|b| (b, i + 1)))
            .or_else(|| page_break(lines[i]).map(|b| (b, i + 1)))
            .or_else(|| contents(lines[i]).map(|b| (b, i + 1)))
            .or_else(|| comment(lines, i))
            .or_else(|| self.quote(lines, i))
            .or_else(|| self.list(lines, i))
            .or_else(|| self.footnote_def(lines, i))
            .or_else(|| self.table(lines, i))
            .or_else(|| self.link_def(lines, i))
            .or_else(|| self.def_list(lines, i))
            .unwrap_or_else(|| self.paragraph(lines, i))
    }

    fn inlines(&self, segments: &[Span]) -> Vec<Inline> {
        parse_inlines_with(self.src, segments, self.defs)
    }

    /// Lines indented 4 columns or more, blank ones between them: code
    /// (they can't continue a paragraph, which ends first).
    fn indented_code(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        if lines[i].is_blank() || lines[i].indent() < 4 {
            return None;
        }
        let mut last = i;
        for (j, l) in lines.iter().enumerate().skip(i) {
            if !l.is_blank() && l.indent() < 4 {
                break;
            }
            if !l.is_blank() {
                last = j;
            }
        }
        let code_lines: Vec<Line> = lines[i..=last].iter().map(|l| l.dedent(4)).collect();
        let code = code_lines.iter().map(|l| l.text).collect::<Vec<_>>().join("\n");
        // All of it, indentation too, so the editor shows each line's alike.
        let span = lines[i].start..lines[last].end();
        let kind = BlockKind::CodeBlock { lang: String::new(), code, code_span: span.clone() };
        Some((Block { kind, span }, last + 1))
    }

    fn fenced_code(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let open = lines[i];
        let indent = open.indent();
        let l = open.block_start()?;
        let (ch, n) = fence(l.text)?;
        let info = l.text[n..].trim();
        if ch == '`' && info.contains('`') {
            return None;
        }
        // Escapes and entities read, as CommonMark has it: `c\+\+` is `c++`.
        let lang = crate::inline::url_text(info.split_whitespace().next().unwrap_or(""));
        let mut j = i + 1;
        let mut end = open.end();
        let mut code_lines = Vec::new();
        while j < lines.len() {
            let line = lines[j];
            if let Some(c) = line.block_start()
                && let Some((cch, cn)) = fence(c.text)
                && cch == ch
                && cn >= n
                && c.text[cn..].trim().is_empty()
            {
                end = line.end();
                j += 1;
                break;
            }
            code_lines.push(line.dedent(indent));
            end = line.end();
            j += 1;
        }
        let code = code_lines.iter().map(|l| l.text).collect::<Vec<_>>().join("\n");
        let code_span = match (code_lines.first(), code_lines.last()) {
            (Some(f), Some(l)) => f.start..l.end(),
            _ => open.end()..open.end(),
        };
        let kind = BlockKind::CodeBlock { lang, code, code_span };
        Some((Block { kind, span: open.start..end }, j))
    }

    fn math_block(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let open = lines[i];
        let l = open.block_start()?;
        let rest = l.text.strip_prefix("$$")?;
        // Single line: `$$ math $$ {#label}`.
        if let Some(close) = rest.find("$$") {
            let math = rest[..close].trim().to_owned();
            let after = &rest[close + 2..];
            let label = trailing_label_all(after)?;
            let kind = BlockKind::MathBlock { math, label };
            return Some((Block { kind, span: open.start..open.end() }, i + 1));
        }
        if !rest.trim().is_empty() {
            return None;
        }
        let mut body = Vec::new();
        for (j, line) in lines.iter().enumerate().skip(i + 1) {
            let t = line.text.trim();
            if let Some(after) = t.strip_prefix("$$") {
                let label = trailing_label_all(after)?;
                let kind = BlockKind::MathBlock { math: body.join("\n"), label };
                return Some((Block { kind, span: open.start..line.end() }, j + 1));
            }
            if let Some(before) = t.strip_suffix("$$") {
                body.push(before.trim_end());
                let kind = BlockKind::MathBlock { math: body.join("\n"), label: None };
                return Some((Block { kind, span: open.start..line.end() }, j + 1));
            }
            body.push(line.text);
        }
        None
    }

    fn container(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let open = lines[i];
        let l = open.block_start()?;
        let colons = l.text.bytes().take_while(|&c| c == b':').count();
        if colons < 3 {
            return None;
        }
        let rest = l.skip(colons);
        let after_ws = rest.text.trim_start();
        let name_len = after_ws.bytes().take_while(|c| c.is_ascii_alphabetic()).count();
        let kind = ContainerKind::from_name(&after_ws[..name_len])?;
        let title_line = rest.skip(rest.text.len() - after_ws.len() + name_len);
        let (title_span, label) = split_label(title_line.trimmed_span(), self.src);
        let title = if title_span.is_empty() { Vec::new() } else { self.inlines(&[title_span]) };

        let mut depth = 0usize;
        let mut close = None;
        for (j, line) in lines.iter().enumerate().skip(i + 1) {
            let t = line.text.trim();
            let c = t.bytes().take_while(|&c| c == b':').count();
            if c >= 3 && line.indent() <= 3 {
                if t[c..].trim().is_empty() {
                    if depth == 0 {
                        close = Some(j);
                        break;
                    }
                    depth -= 1;
                } else {
                    depth += 1;
                }
            }
        }
        let (inner_end, next, end) = match close {
            Some(j) => (j, j + 1, lines[j].end()),
            None => (lines.len(), lines.len(), lines.last().map_or(open.end(), |l| l.end())),
        };
        let blocks = self.blocks(&lines[i + 1..inner_end]);
        let kind = BlockKind::Container { kind, title, label, blocks, fence: Fence::Colons };
        Some((Block { kind, span: open.start..end }, next))
    }

    fn heading(&self, line: Line<'a>) -> Option<Block> {
        let l = line.block_start()?;
        let level = l.text.bytes().take_while(|&c| c == b'#').count();
        if !(1..=6).contains(&level) {
            return None;
        }
        let rest = l.skip(level);
        if !(rest.text.is_empty() || rest.text.starts_with([' ', '\t'])) {
            return None;
        }
        let mut span = rest.trimmed_span();
        // Optional closing sequence: ` ###`.
        let t = &self.src[span.clone()];
        let without = t.trim_end_matches('#');
        if without.len() < t.len() && (without.is_empty() || without.ends_with([' ', '\t'])) {
            span.end = span.start + without.trim_end().len();
        }
        let (span, label) = split_label(span, self.src);
        let content = if span.is_empty() { Vec::new() } else { self.inlines(&[span]) };
        let kind = BlockKind::Heading { level: level as u8, content, label, align: Align::None };
        Some(Block { kind, span: line.start..line.end() })
    }

    fn quote(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let strip = |line: &Line<'a>| -> Option<Line<'a>> {
            let l = line.block_start()?;
            let r = l.text.strip_prefix('>')?;
            let skip = 1 + usize::from(r.starts_with(' '));
            Some(l.skip(skip))
        };
        strip(&lines[i])?;
        let mut inner = Vec::new();
        let mut j = i;
        let mut last_blank = false;
        // Whether it may hold code, which a line without `>` can't continue.
        let mut may_code = false;
        while j < lines.len() {
            if let Some(l) = strip(&lines[j]) {
                last_blank = l.is_blank();
                may_code |= !last_blank && l.block_start().is_none_or(|s| fence(s.text).is_some());
                inner.push(l);
            } else if !lines[j].is_blank()
                && !last_blank
                && !self.interrupts(lines[j])
                && (!may_code
                    || !matches!(self.blocks(&inner).last().map(|b| &b.kind), Some(BlockKind::CodeBlock { .. })))
            {
                // Lazy paragraph continuation.
                inner.push(lines[j]);
            } else {
                break;
            }
            j += 1;
        }
        let span = lines[i].start..lines[j - 1].end();
        if let Some((kind, title, label)) = inner.first().and_then(|l| self.alert_head(*l)) {
            let blocks = self.blocks(&inner[1..]);
            let kind = BlockKind::Container { kind, title, label, blocks, fence: Fence::Alert };
            return Some((Block { kind, span }, j));
        }
        let blocks = self.blocks(&inner);
        Some((Block { kind: BlockKind::Quote(blocks), span }, j))
    }

    /// `<details>` (or `<details open>`), as READMEs fold a section away:
    /// its `<summary>`, on that line or the next, is the title, and it ends
    /// at the `</details>` line that matches. Unclosed, it is text.
    fn details(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let open = lines[i].block_start()?;
        let lower = open.text.to_ascii_lowercase();
        let after = if lower.starts_with("<details>") {
            9
        } else if lower.starts_with("<details ") {
            lower.find('>')? + 1
        } else {
            return None;
        };
        let mut depth = 0usize;
        let close = (i + 1..lines.len()).find(|&j| {
            let t = lines[j].text.trim().to_ascii_lowercase();
            if t.starts_with("<details") {
                depth += 1;
            } else if t == "</details>" {
                if depth == 0 {
                    return true;
                }
                depth -= 1;
            }
            false
        })?;
        // The summary: after `<details>`, or alone on the next line.
        let summary = |line: Line<'a>| -> Option<Span> {
            let t = line.text.trim_start();
            let lead = line.text.len() - t.len();
            let lower = t.to_ascii_lowercase();
            let rest = lower.strip_prefix("<summary>")?;
            let end = rest.find("</summary>")?;
            rest[end + 10..].trim().is_empty().then_some(())?;
            Some(line.skip(lead + 9).start..line.start + lead + 9 + end)
        };
        let (title_span, body_from) = match summary(open.skip(after)) {
            Some(s) => (Some(s), i + 1),
            None if open.text[after..].trim().is_empty() => match lines.get(i + 1).filter(|_| i + 1 < close) {
                Some(&next) => summary(next).map_or((None, i + 1), |s| (Some(s), i + 2)),
                None => (None, i + 1),
            },
            None => return None,
        };
        let title = match title_span {
            Some(s) => {
                let t = &self.src[s.clone()];
                let s = s.start + (t.len() - t.trim_start().len())..s.end - (t.len() - t.trim_end().len());
                if s.is_empty() { Vec::new() } else { self.inlines(&[s]) }
            }
            None => Vec::new(),
        };
        let blocks = self.blocks(&lines[body_from..close]);
        let kind =
            BlockKind::Container { kind: ContainerKind::Details, title, label: None, blocks, fence: Fence::Details };
        Some((Block { kind, span: lines[i].start..lines[close].end() }, close + 1))
    }

    /// `<p align="center">…</p>` or `<div align="center">…</div>` (or
    /// `right`, `left`, or a `text-align` style), or neither aligned. A `<p>` holds a paragraph,
    /// closed before a blank line; a `<div>` holds blocks, to the
    /// `</div>` line that matches, or a paragraph closed on its own line.
    /// A `<center>` is a centered `<div>`, and a `<blockquote>` a quote
    /// written so. Otherwise it is text.
    fn aligned(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let open = lines[i].block_start()?;
        let (tag, (open_len, attrs)) = ["p", "div", "center", "blockquote"]
            .into_iter()
            .find_map(|t| crate::inline::open_tag(open.text, t).map(|o| (t, o)))?;
        let plain = if tag == "center" { Align::Center } else { Align::None };
        let align = html_align(&attrs).unwrap_or(plain);
        let wrap = |blocks| match tag {
            "blockquote" => BlockKind::Quote(blocks),
            _ => BlockKind::Aligned { align, blocks },
        };
        let close = format!("</{tag}>");
        let rest = open.skip(open_len);
        // Where `close` ends `line`, if it does: the span before it.
        let before_close = |line: Line<'a>| -> Option<Span> {
            let t = line.text.trim_end().to_ascii_lowercase();
            t.ends_with(&close).then(|| line.start..line.start + t.len() - close.len())
        };
        let trim = |s: Span| Line { start: s.start, text: &self.src[s] }.trimmed_span();
        let mut pieces = Vec::new();
        let end = if let Some(s) = before_close(rest) {
            pieces.push(trim(s));
            i
        } else if tag != "p" && rest.is_blank() {
            let mut depth = 0usize;
            let open = format!("<{tag}");
            let close_at = (i + 1..lines.len()).find(|&j| {
                let t = lines[j].text.trim().to_ascii_lowercase();
                if t.starts_with(&open) {
                    depth += 1;
                } else if t == close {
                    if depth == 0 {
                        return true;
                    }
                    depth -= 1;
                }
                false
            })?;
            let kind = wrap(self.blocks(&lines[i + 1..close_at]));
            return Some((Block { kind, span: lines[i].start..lines[close_at].end() }, close_at + 1));
        } else {
            pieces.push(rest.trimmed_span());
            let mut j = i + 1;
            loop {
                let line = *lines.get(j)?;
                if line.is_blank() {
                    return None;
                }
                if let Some(s) = before_close(line) {
                    pieces.push(trim(s));
                    break j;
                }
                pieces.push(line.trimmed_span());
                j += 1;
            }
        };
        pieces.retain(|s| !s.is_empty());
        let (first, last) = (pieces.first()?.start, pieces.last()?.end);
        let para = Block { kind: BlockKind::Paragraph(self.inlines(&pieces)), span: first..last };
        Some((Block { kind: wrap(vec![para]), span: lines[i].start..lines[end].end() }, end + 1))
    }

    /// `<ul>` or `<ol>` (from its `start`) of `<li>` items, each what it
    /// holds: its text a paragraph, and any list in it a list. It ends
    /// on the line its close tag ends; unclosed, or with text outside its
    /// items, it is text.
    fn html_list(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let open = lines[i].block_start()?;
        let (list, end) = self.list_at(open.start)?;
        let j = (i..lines.len()).find(|&j| end <= lines[j].start + lines[j].text.len())?;
        if !self.src[end..lines[j].start + lines[j].text.len()].trim().is_empty() {
            return None;
        }
        Some((Block { kind: BlockKind::List(list), span: lines[i].start..lines[j].end() }, j + 1))
    }

    /// `<dl>` of `<dt>` terms, each with the `<dd>` definitions after it:
    /// a definition list, each a paragraph of what it holds. It ends on
    /// the line `</dl>` ends; unclosed, holding a `<dl>`, a definition
    /// before any term, or text outside them, it is text.
    fn html_definitions(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let open = lines[i].block_start()?;
        let (open_len, _) = crate::inline::open_tag(open.text, "dl")?;
        let close_line =
            (i..lines.len()).find(|&j| lines[j].text.trim_end().to_ascii_lowercase().ends_with("</dl>"))?;
        let start = open.start + open_len;
        let end = lines[close_line].start + lines[close_line].text.trim_end().len() - "</dl>".len();
        if start > end {
            return None;
        }
        // Lowercasing ASCII keeps every byte where it was.
        let lower = self.src[start..end].to_ascii_lowercase();
        if lower.contains("<dl") {
            return None;
        }
        let tags: Vec<usize> = lower
            .match_indices('<')
            .map(|(p, _)| p)
            .filter(|&p| tag_at(&lower, p, "<dt") || tag_at(&lower, p, "<dd"))
            .collect();
        if tags.first().is_none_or(|&f| !lower[..f].trim().is_empty() || !tag_at(&lower, f, "<dt")) {
            return None;
        }
        let mut items: Vec<DefItem> = Vec::new();
        for (k, &s) in tags.iter().enumerate() {
            let next = tags.get(k + 1).copied().unwrap_or(lower.len());
            let name = if tag_at(&lower, s, "<dt") { "dt" } else { "dd" };
            let (marker_len, _) = crate::inline::open_tag(&self.src[start + s..start + next], name)?;
            let from = s + marker_len;
            let close = format!("</{name}>");
            let to = lower[from..next].find(&close).map_or(next, |e| from + e);
            if to < next && !lower[to + close.len()..next].trim().is_empty() {
                return None;
            }
            // What it holds, line by line, trimmed.
            let mut pieces = Vec::new();
            let mut at = start + from;
            for part in self.src[start + from..start + to].split('\n') {
                let span = Line { start: at, text: part }.trimmed_span();
                if !span.is_empty() {
                    pieces.push(span);
                }
                at += part.len() + 1;
            }
            let para = match (pieces.first(), pieces.last()) {
                (Some(f), Some(l)) => {
                    Some(Block { kind: BlockKind::Paragraph(self.inlines(&pieces)), span: f.start..l.end })
                }
                _ => None,
            };
            if name == "dt" {
                let empty = start + from..start + from;
                let term = para.unwrap_or(Block { kind: BlockKind::Paragraph(Vec::new()), span: empty });
                items.push(DefItem { term, defs: Vec::new() });
            } else {
                let marker = start + s..start + from;
                let blocks: Vec<Block> = para.into_iter().collect();
                let span = marker.start..blocks.last().map_or(marker.end, |b| b.span.end);
                items.last_mut()?.defs.push(Definition { span, marker, blocks });
            }
        }
        let span = lines[i].start..lines[close_line].end();
        Some((Block { kind: BlockKind::DefList(items), span }, close_line + 1))
    }

    /// The `<ul>` or `<ol>` at `at`: its list, and where its close tag
    /// ends.
    fn list_at(&self, at: usize) -> Option<(List, usize)> {
        let (tag, (open_len, attrs)) =
            ["ul", "ol"].into_iter().find_map(|t| crate::inline::open_tag(&self.src[at..], t).map(|o| (t, o)))?;
        // Lowercasing ASCII keeps every byte where it was.
        let lower = self.src[at..].to_ascii_lowercase();
        let body = open_len..list_close(&lower, open_len)?;
        let close = format!("</{tag}>");
        if !lower[body.end..].starts_with(&close) {
            return None;
        }
        let starts = top_level(&lower, body.clone(), "<li");
        if starts.first().is_none_or(|&f| !lower[body.start..f].trim().is_empty()) {
            return None;
        }
        let mut items = Vec::new();
        for (k, &s) in starts.iter().enumerate() {
            let next = starts.get(k + 1).copied().unwrap_or(body.end);
            let (marker_len, _) = crate::inline::open_tag(&self.src[at + s..at + next], "li")?;
            let from = s + marker_len;
            let to = top_level(&lower, from..next, "</li>").first().copied().unwrap_or(next);
            // Text typed after its `</li>` (at the end of its line) is its
            // too, as a browser shows it there.
            let after = if to < next { to + "</li>".len() } else { next };
            // Its text, line by line, trimmed, a paragraph; a list, a list.
            let mut blocks = Vec::new();
            let mut pos = from;
            loop {
                let nested =
                    top_level(&lower, pos..to, "<ul").into_iter().chain(top_level(&lower, pos..to, "<ol")).min();
                let mut pieces = Vec::new();
                let ranges = match nested {
                    Some(n) => [pos..n, n..n],
                    None => [pos..to, after..next],
                };
                for range in ranges {
                    let mut start = at + range.start;
                    for part in self.src[at + range.start..at + range.end].split('\n') {
                        let span = Line { start, text: part }.trimmed_span();
                        if !span.is_empty() {
                            pieces.push(span);
                        }
                        start += part.len() + 1;
                    }
                }
                if let (Some(f), Some(l)) = (pieces.first(), pieces.last()) {
                    let span = f.start..l.end;
                    blocks.push(Block { kind: BlockKind::Paragraph(self.inlines(&pieces)), span });
                }
                let Some(n) = nested else { break };
                let (list, end) = self.list_at(at + n)?;
                blocks.push(Block { kind: BlockKind::List(list), span: at + n..end });
                pos = end - at;
            }
            let marker = at + s..at + from;
            let item_end = blocks.last().map_or(marker.end, |b| b.span.end);
            items.push(ListItem { span: marker.start..item_end, marker, task: None, blocks });
        }
        let first = attrs.iter().find(|(k, _)| k == "start").and_then(|(_, v)| v.trim().parse().ok());
        let list = List { ordered: tag == "ol", start: first.unwrap_or(1), tight: true, items };
        Some((list, at + body.end + close.len()))
    }

    /// `<pre>…</pre>` (or `<pre><code>…</code></pre>`), as READMEs set
    /// out text as written: a code block of what it holds, its entities
    /// the characters they name. It ends at the line `</pre>` ends; with
    /// other tags inside, it is text.
    fn html_pre(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        const CLOSE: &str = "</pre>";
        let open = lines[i].block_start()?;
        let (open_len, _) = crate::inline::open_tag(open.text, "pre")?;
        let close = (i..lines.len()).find(|&j| lines[j].text.trim_end().to_ascii_lowercase().ends_with(CLOSE))?;
        let mut span = open.start + open_len..lines[close].start + lines[close].text.trim_end().len() - CLOSE.len();
        if span.start > span.end {
            return None;
        }
        // Lowercasing ASCII keeps every byte where it was.
        let lower = self.src[span.clone()].to_ascii_lowercase();
        if let Some((n, _)) = crate::inline::open_tag(&lower, "code")
            && lower.ends_with("</code>")
            && n <= lower.len() - "</code>".len()
        {
            span = span.start + n..span.end - "</code>".len();
        }
        // A line break just inside the tags is not the text's.
        if self.src[span.clone()].starts_with('\n') {
            span.start += 1;
        }
        if span.start < span.end && self.src[span.clone()].ends_with('\n') {
            span.end -= 1;
        }
        let raw = &self.src[span.clone()];
        if raw.contains('<') {
            return None;
        }
        let code = html_escape::decode_html_entities(raw).into_owned();
        let kind = BlockKind::CodeBlock { lang: String::new(), code, code_span: span };
        Some((Block { kind, span: lines[i].start..lines[close].end() }, close + 1))
    }

    /// An HTML `<table>`, as READMEs lay out a grid: its `<tr>` rows of
    /// `<td>` and `<th>` cells, the first row the header, a cell's
    /// `colspan` and `align` kept. It ends at the line `</table>` ends;
    /// unclosed, or with a table inside, it is text.
    fn html_table(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let open = lines[i].block_start()?;
        crate::inline::open_tag(open.text, "table")?;
        let close = (i..lines.len()).find(|&j| lines[j].text.trim_end().to_ascii_lowercase().ends_with("</table>"))?;
        let start = open.start;
        let end = lines[close].start + lines[close].text.trim_end().len();
        // Lowercasing ASCII keeps every byte where it was.
        let lower = self.src[start..end].to_ascii_lowercase();
        if lower[1..].contains("<table") {
            return None;
        }
        let at = |p: usize| start + p;
        // Where each tag `<name` (not a longer name) starts, from `from`.
        let find_tag = |name: &str, from: usize, to: usize| -> Option<usize> {
            let mut p = from;
            while let Some(q) = lower[p..to].find(name) {
                let q = p + q;
                let next = lower.as_bytes().get(q + name.len()).copied().unwrap_or(b'>');
                if next == b'>' || next == b'/' || next.is_ascii_whitespace() {
                    return Some(q);
                }
                p = q + 1;
            }
            None
        };
        let mut rows: Vec<Vec<Cell>> = Vec::new();
        let mut aligns: Vec<Align> = Vec::new();
        // Whether the first row has a `<th>`, making it a header.
        let mut heads = false;
        // By column, a cell above still spanning down: rows left, and
        // its width in columns.
        let mut down: Vec<(usize, usize)> = Vec::new();
        // Under a cell spanning down, the cells it covers in this row.
        let covered = |row: &mut Vec<Cell>, down: &mut Vec<(usize, usize)>, at: usize| {
            while let Some((left, width)) = down.get_mut(row.len()).filter(|(left, _)| *left > 0) {
                *left -= 1;
                let width = *width;
                row.push(Cell { span: at..at, content: Vec::new(), merge: Merge::Up });
                for _ in 1..width {
                    row.push(Cell { span: at..at, content: Vec::new(), merge: Merge::Left });
                }
            }
        };
        let mut p = 0;
        while let Some(tr) = find_tag("<tr", p, lower.len()) {
            let row_end = lower[tr..].find("</tr>").map(|e| tr + e).or_else(|| find_tag("<tr", tr + 3, lower.len()));
            let row_end = row_end.unwrap_or(lower.len());
            let mut row = Vec::new();
            let mut c = tr;
            loop {
                let td = find_tag("<td", c, row_end);
                let th = find_tag("<th", c, row_end);
                let Some(cell) = td.into_iter().chain(th).min() else { break };
                let name = if Some(cell) == td { "td" } else { "th" };
                let (open_len, attrs) = crate::inline::open_tag(&self.src[at(cell)..at(row_end)], name)?;
                let from = cell + open_len;
                let close_tag = format!("</{name}>");
                let next = [find_tag("<td", from, row_end), find_tag("<th", from, row_end)].into_iter().flatten().min();
                let to = lower[from..row_end]
                    .find(&close_tag)
                    .map(|e| from + e)
                    .into_iter()
                    .chain(next)
                    .min()
                    .unwrap_or(row_end);
                // Its text, line by line, trimmed.
                let mut pieces = Vec::new();
                let mut s = at(from);
                for part in self.src[at(from)..at(to)].split('\n') {
                    let span = Line { start: s, text: part }.trimmed_span();
                    if !span.is_empty() {
                        pieces.push(span);
                    }
                    s += part.len() + 1;
                }
                let span = pieces.first().map_or(at(from)..at(from), |f| f.start..pieces.last().unwrap().end);
                let content = if pieces.is_empty() { Vec::new() } else { self.inlines(&pieces) };
                covered(&mut row, &mut down, at(cell));
                let col = row.len();
                if let Some(a) = html_align(&attrs) {
                    aligns.resize(aligns.len().max(col + 1), Align::None);
                    if aligns[col] == Align::None {
                        aligns[col] = a;
                    }
                }
                heads |= rows.is_empty() && name == "th";
                row.push(Cell { span: span.clone(), content, merge: Merge::None });
                let number = |name: &str| -> usize {
                    let n = attrs.iter().find(|(k, _)| k == name).and_then(|(_, v)| v.trim().parse().ok());
                    n.unwrap_or(1).clamp(1, 64)
                };
                let spans = number("colspan");
                for _ in 1..spans {
                    row.push(Cell { span: span.end..span.end, content: Vec::new(), merge: Merge::Left });
                }
                // A header cell spans no rows, as in the PDF and Word.
                if !rows.is_empty() && number("rowspan") > 1 {
                    down.resize(down.len().max(col + 1), (0, 0));
                    down[col] = (number("rowspan") - 1, spans);
                }
                c = if to < row_end && lower[to..].starts_with(&close_tag) { to + close_tag.len() } else { to };
            }
            if !row.is_empty() {
                covered(&mut row, &mut down, at(row_end));
                rows.push(row);
            }
            p = row_end.max(tr + 3);
        }
        if rows.is_empty() {
            return None;
        }
        let cols = rows.iter().map(Vec::len).max().unwrap_or(1);
        aligns.resize(cols, Align::None);
        let header = rows.remove(0);
        let table = Table { aligns, header, rows, caption: None, label: None, html: true, headless: !heads };
        Some((Block { kind: BlockKind::Table(table), span: lines[i].start..lines[close].end() }, close + 1))
    }

    /// `<h1>…</h1>` to `<h6>`, on a line of its own, as READMEs head
    /// themselves `<h1 align="center">`: a heading, so aligned.
    fn html_heading(&self, line: Line<'a>) -> Option<Block> {
        let l = line.block_start()?;
        let level = match l.text.as_bytes().get(..3)? {
            [b'<', b'h' | b'H', d @ b'1'..=b'6'] => d - b'0',
            _ => return None,
        };
        let tag = format!("h{level}");
        let (open_len, attrs) = crate::inline::open_tag(l.text, &tag)?;
        let t = l.text.trim_end();
        let close = format!("</{tag}>");
        if t.len() < open_len + close.len()
            || !t.as_bytes()[t.len() - close.len()..].eq_ignore_ascii_case(close.as_bytes())
        {
            return None;
        }
        let inner = Line { start: l.start + open_len, text: &t[open_len..t.len() - close.len()] }.trimmed_span();
        if inner.is_empty() {
            return None;
        }
        let align =
            if attrs.iter().any(|(k, _)| k == "align" || k == "style") { html_align(&attrs)? } else { Align::None };
        let kind = BlockKind::Heading { level, content: self.inlines(&[inner]), label: None, align };
        Some(Block { kind, span: line.start..line.end() })
    }

    /// A quote's first line `[!NOTE]` (`TIP`, `IMPORTANT`, `WARNING`,
    /// `CAUTION`), as GitHub marks an alert: the callout's kind,
    /// and the title and label written after it, as Obsidian allows.
    fn alert_head(&self, line: Line<'a>) -> Option<(ContainerKind, Vec<Inline>, Option<String>)> {
        let t = line.text.trim_start();
        let lead = line.text.len() - t.len();
        let rest = t.strip_prefix("[!")?;
        let close = rest.find(']')?;
        let name = &rest[..close];
        let kind = ContainerKind::from_name(name).filter(|k| k.is_callout() && *k != ContainerKind::Details)?;
        let (title_span, label) = split_label(line.skip(lead + 2 + close + 1).trimmed_span(), self.src);
        let title = if title_span.is_empty() { Vec::new() } else { self.inlines(&[title_span]) };
        Some((kind, title, label))
    }

    fn list(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let first = list_marker(lines[i])?;
        let mut items = Vec::new();
        let mut j = i;
        let mut tight = true;
        let mut prev_ended_blank = false;
        while j < lines.len() {
            let Some(m) = list_marker(lines[j]) else { break };
            // `* * *` is a rule, not an item.
            if !m.same_list(&first) || thematic_break(lines[j]).is_some() {
                break;
            }
            if prev_ended_blank {
                tight = false;
            }
            let (item, next, inner_blank, ended_blank) = self.list_item(lines, j, &m);
            if inner_blank {
                tight = false;
            }
            items.push(item);
            prev_ended_blank = ended_blank;
            j = next;
            // Skip blank lines between items.
            let mut k = j;
            while k < lines.len() && lines[k].is_blank() {
                k += 1;
            }
            if k < lines.len() && k > j && list_marker(lines[k]).is_some_and(|n| n.same_list(&first)) {
                prev_ended_blank = true;
                j = k;
            }
        }
        let span = lines[i].start..items.last().map_or(lines[i].end(), |it: &ListItem| it.span.end);
        let list = List { ordered: first.ordered, start: first.number, tight, items };
        Some((Block { kind: BlockKind::List(list), span }, j))
    }

    /// Returns the item, the next line index, whether blank lines separate
    /// blocks inside the item, and whether the item was followed by a blank.
    fn list_item(&self, lines: &[Line<'a>], i: usize, m: &Marker) -> (ListItem, usize, bool, bool) {
        let line = lines[i];
        let mut first = line.skip(m.content_offset);
        let mut marker = line.start + m.marker_start..line.start + m.marker_end;
        let mut task = None;
        for (pat, done) in [("[ ] ", false), ("[x] ", true), ("[X] ", true)] {
            if first.text.starts_with(pat) || first.text == pat.trim_end() {
                task = Some(done);
                let n = pat.len().min(first.text.len());
                marker.end = first.start + 3;
                first = first.skip(n);
                break;
            }
        }
        let mut inner = vec![first];
        let mut j = i + 1;
        let mut last_blank = first.is_blank();
        while j < lines.len() {
            let l = lines[j];
            if l.is_blank() {
                inner.push(l.dedent(m.width));
                last_blank = true;
            } else if l.indent() >= m.width {
                inner.push(l.dedent(m.width));
                last_blank = false;
            } else if !last_blank && !self.interrupts(l) && list_marker(l).is_none() {
                inner.push(l);
            } else {
                break;
            }
            j += 1;
        }
        // Trailing blank lines belong to the list, not the item.
        let mut ended_blank = false;
        while inner.len() > 1 && inner.last().is_some_and(|l| l.is_blank()) {
            inner.pop();
            j -= 1;
            ended_blank = true;
        }
        let end = inner.last().map_or(line.end(), |l| l.end()).max(marker.end);
        let blocks = self.blocks(&inner);
        // A blank line between two of its blocks makes the list loose, as
        // CommonMark has it; not one in a code block or a nested item.
        let inner_blank =
            blocks.windows(2).any(|w| self.src[w[0].span.end..w[1].span.start].matches('\n').count() >= 2);
        let item = ListItem { span: line.start..end, marker, task, blocks };
        (item, j, inner_blank, ended_blank)
    }

    fn footnote_def(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let l = lines[i].block_start()?;
        let r = l.text.strip_prefix("[^")?;
        let id_len = r.bytes().take_while(|c| is_label_byte(*c)).count();
        if id_len == 0 || !r[id_len..].starts_with("]:") {
            return None;
        }
        let id = r[..id_len].to_owned();
        let first = l.skip(2 + id_len + 2);
        let first = first.skip(first.text.len() - first.text.trim_start().len());
        let mut inner = vec![first];
        let mut j = i + 1;
        let mut last_blank = false;
        while j < lines.len() {
            let line = lines[j];
            if line.is_blank() {
                last_blank = true;
                inner.push(line);
            } else if line.indent() >= 4 {
                last_blank = false;
                inner.push(line.dedent(4));
            } else if !last_blank && !self.interrupts(line) && !line.text.trim_start().starts_with("[^") {
                inner.push(line);
            } else {
                break;
            }
            j += 1;
        }
        while inner.len() > 1 && inner.last().is_some_and(|l| l.is_blank()) {
            inner.pop();
            j -= 1;
        }
        let blocks = self.blocks(&inner);
        let span = lines[i].start..inner.last().map_or(lines[i].end(), |l| l.end());
        Some((Block { kind: BlockKind::FootnoteDef { id, blocks }, span }, j))
    }

    /// A link reference definition, if `defs` took it (so it starts no
    /// paragraph).
    fn link_def(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let (label, url, _, used) = link_def_at(lines, i)?;
        let span = lines[i].start..lines[i + used - 1].end();
        self.defs.contains_key(&label).then_some((Block { kind: BlockKind::LinkDef { label, url }, span }, i + used))
    }

    /// Where the definitions of a term on line `i` start: the next line, or
    /// the one after a blank line.
    fn term_at(&self, lines: &[Line<'a>], i: usize) -> Option<usize> {
        let line = lines[i];
        if line.is_blank() || def_marker(line).is_some() || self.interrupts(line) || list_marker(line).is_some() {
            return None;
        }
        let k = if lines.get(i + 1)?.is_blank() { i + 2 } else { i + 1 };
        def_marker(*lines.get(k)?).map(|_| k)
    }

    /// A definition list: terms each followed by one or more `: ` lines.
    fn def_list(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let mut items = Vec::new();
        let (mut j, mut k) = (i, self.term_at(lines, i)?);
        loop {
            let term = self.paragraph(&lines[j..=j], 0).0;
            let mut defs = Vec::new();
            loop {
                let (def, next) = self.definition(lines, k);
                defs.push(def);
                j = next;
                // Another definition of the same term, after at most a blank line.
                let after = if lines.get(j).is_some_and(Line::is_blank) { j + 1 } else { j };
                match lines.get(after) {
                    Some(&l) if def_marker(l).is_some() => k = after,
                    _ => break,
                }
            }
            items.push(DefItem { term, defs });
            // The next term, after at most a blank line.
            let next = if lines.get(j).is_some_and(Line::is_blank) { j + 1 } else { j };
            match (next < lines.len()).then(|| self.term_at(lines, next)).flatten() {
                Some(nk) => (j, k) = (next, nk),
                None => break,
            }
        }
        let end = items.last().and_then(|it| it.defs.last()).map_or(lines[i].end(), |d| d.span.end);
        Some((Block { kind: BlockKind::DefList(items), span: lines[i].start..end }, j))
    }

    /// The definition on line `i`, and the line after it.
    fn definition(&self, lines: &[Line<'a>], i: usize) -> (Definition, usize) {
        let line = lines[i];
        let first = line.skip(def_marker(line).unwrap_or(0));
        let marker = line.start + (line.text.len() - line.text.trim_start().len())..first.start;
        let mut inner = vec![first];
        let mut j = i + 1;
        let mut last_blank = false;
        while j < lines.len() {
            let l = lines[j];
            if l.is_blank() {
                last_blank = true;
                inner.push(l);
            } else if l.indent() >= 4 {
                last_blank = false;
                inner.push(l.dedent(4));
            } else if !last_blank && !self.interrupts(l) && def_marker(l).is_none() && self.term_at(lines, j).is_none()
            {
                // A lazy line, unless it is the next term.
                inner.push(l);
            } else {
                break;
            }
            j += 1;
        }
        while inner.len() > 1 && inner.last().is_some_and(|l| l.is_blank()) {
            inner.pop();
            j -= 1;
        }
        let span = marker.start..inner.last().map_or(line.end(), |l| l.end());
        (Definition { span, marker, blocks: self.blocks(&inner) }, j)
    }

    fn table(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let head = lines[i].block_start()?;
        let delim = lines.get(i + 1)?.block_start()?;
        if !head.text.contains('|') {
            return None;
        }
        let aligns: Vec<Align> =
            split_cells(delim).iter().map(|c| delim_align(&self.src[c.clone()])).collect::<Option<_>>()?;
        let header_cells = split_cells(head);
        if aligns.is_empty() || header_cells.len() != aligns.len() {
            return None;
        }
        let cols = aligns.len();
        let header = self.cells(&header_cells, cols, head.end());
        let mut rows = Vec::new();
        let mut j = i + 2;
        let mut end = delim.end();
        while j < lines.len() {
            let l = lines[j];
            if l.is_blank() || !l.text.contains('|') || self.interrupts(l) {
                break;
            }
            let l = l.dedent(3);
            rows.push(self.cells(&split_cells(l), cols, l.end()));
            end = l.end();
            j += 1;
        }
        // Optional caption: `: Caption {#tbl-x}` or `Table: Caption`.
        let mut caption = None;
        let mut label = None;
        if let Some(l) = lines.get(j).and_then(|l| l.block_start()) {
            let skip = if l.text.starts_with(": ") {
                Some(2)
            } else if l.text.starts_with("Table: ") {
                Some(7)
            } else {
                None
            };
            if let Some(skip) = skip {
                let (span, lab) = split_label(l.skip(skip).trimmed_span(), self.src);
                caption = Some(self.inlines(&[span]));
                label = lab;
                end = l.end();
                j += 1;
            }
        }
        let table = Table { aligns, header, rows, caption, label, html: false, headless: false };
        Some((Block { kind: BlockKind::Table(table), span: lines[i].start..end }, j))
    }

    fn cells(&self, spans: &[Span], cols: usize, row_end: usize) -> Vec<Cell> {
        (0..cols)
            .map(|c| match spans.get(c) {
                Some(span) => {
                    let text = &self.src[span.clone()];
                    let merge = match text {
                        "<" => Merge::Left,
                        "^" => Merge::Up,
                        _ => Merge::None,
                    };
                    let content = if span.is_empty() || merge != Merge::None {
                        Vec::new()
                    } else {
                        let mut content = self.inlines(std::slice::from_ref(span));
                        unescape_pipes(&mut content);
                        content
                    };
                    Cell { span: span.clone(), content, merge }
                }
                None => Cell { span: row_end..row_end, content: Vec::new(), merge: Merge::None },
            })
            .collect()
    }

    fn paragraph(&self, lines: &[Line<'a>], i: usize) -> (Block, usize) {
        let mut j = i + 1;
        while j < lines.len() && !lines[j].is_blank() {
            // Underlined with `===` or `---`: a heading (before `---` can
            // be a rule).
            if let Some(level) = setext_underline(lines[j]) {
                return (self.setext_heading(&lines[i..j], lines[j], level), j + 1);
            }
            if self.interrupts(lines[j]) {
                break;
            }
            j += 1;
        }
        let mut segments: Vec<Span> = lines[i..j]
            .iter()
            .map(|l| {
                let lead = l.text.len() - l.text.trim_start().len();
                l.start + lead..l.end()
            })
            .collect();
        if let Some(last) = segments.last_mut() {
            let t = &self.src[last.clone()];
            last.end = last.start + t.trim_end().len();
        }
        let inlines = self.inlines(&segments);
        let span = lines[i].start..lines[j - 1].end();
        let kind = match inlines.as_slice() {
            [img @ Inline { kind: InlineKind::Image { id, .. }, .. }] => {
                BlockKind::Figure { label: id.clone(), image: img.clone() }
            }
            _ => BlockKind::Paragraph(inlines),
        };
        (Block { kind, span }, j)
    }

    /// A heading written as the `lines` of text over an `underline`.
    fn setext_heading(&self, lines: &[Line<'a>], underline: Line<'a>, level: u8) -> Block {
        let mut segments: Vec<Span> = lines.iter().map(|l| l.trimmed_span()).collect();
        let (last, label) = split_label(segments.pop().unwrap_or_default(), self.src);
        segments.push(last);
        let content = self.inlines(&segments);
        let kind = BlockKind::Heading { level, content, label, align: Align::None };
        Block { kind, span: lines[0].start..underline.end() }
    }

    /// Whether `line` starts a block that ends a running paragraph.
    fn interrupts(&self, line: Line<'a>) -> bool {
        let Some(l) = line.block_start() else { return false };
        let t = l.text;
        fence(t).is_some()
            || t.starts_with("$$")
            || (t.starts_with(":::")
                && t.trim_start_matches(':').trim_start().starts_with(|c: char| c.is_ascii_alphabetic()))
            || self.heading(line).is_some()
            || thematic_break(line).is_some()
            || page_break(line).is_some()
            || t.starts_with('>')
            // The marker's offset counts from `line`, indentation and all.
            || list_marker(line).is_some_and(|m| (!m.ordered || m.number == 1) && !line.skip(m.content_offset).is_blank())
    }
}

/// The level of the heading `line` underlines, if it is a setext one: `=`
/// (1) or `-` (2) alone, indented at most 3 columns.
fn setext_underline(line: Line) -> Option<u8> {
    let t = line.block_start()?.text.trim_end();
    match t.as_bytes().first()? {
        b'=' if t.bytes().all(|c| c == b'=') => Some(1),
        b'-' if t.bytes().all(|c| c == b'-') => Some(2),
        _ => None,
    }
}

/// Where a definition's text starts in `line`, if it is one: `:` and a
/// space or tab, indented at most 3 columns.
fn def_marker(line: Line) -> Option<usize> {
    let l = line.block_start()?;
    let rest = l.text.strip_prefix(':')?;
    let ws = rest.len() - rest.trim_start_matches([' ', '\t']).len();
    (ws > 0).then(|| l.start - line.start + 1 + ws)
}

fn thematic_break(line: Line) -> Option<Block> {
    let l = line.block_start()?;
    // Or HTML's `<hr>`, as READMEs write it, attributes and all.
    if crate::inline::open_tag(l.text.trim_end(), "hr").is_some_and(|(n, _)| n == l.text.trim_end().len()) {
        return Some(Block { kind: BlockKind::ThematicBreak, span: line.start..line.end() });
    }
    let mut chars = l.text.chars().filter(|c| !c.is_whitespace());
    let first = chars.next()?;
    if !matches!(first, '-' | '*' | '_') {
        return None;
    }
    let mut n = 1;
    for c in chars {
        if c != first {
            return None;
        }
        n += 1;
    }
    (n >= 3).then(|| Block { kind: BlockKind::ThematicBreak, span: line.start..line.end() })
}

/// `\newpage` or `\pagebreak`, as LaTeX and pandoc write it.
fn page_break(line: Line) -> Option<Block> {
    let l = line.block_start()?;
    matches!(l.text.trim_end(), "\\newpage" | "\\pagebreak")
        .then(|| Block { kind: BlockKind::PageBreak, span: line.start..line.end() })
}

/// `[TOC]`, any case, as Typora writes a table of contents.
fn contents(line: Line) -> Option<Block> {
    let l = line.block_start()?;
    l.text
        .trim_end()
        .eq_ignore_ascii_case("[toc]")
        .then(|| Block { kind: BlockKind::Contents, span: line.start..line.end() })
}

/// `<!--` starting a line, to the line whose `-->` ends it (nothing after
/// that but spaces). Unclosed, it is text: the rest of the document
/// doesn't vanish while one is being typed.
fn comment(lines: &[Line], i: usize) -> Option<(Block, usize)> {
    let open = lines[i];
    let l = open.block_start()?;
    let mut rest = l.text.strip_prefix("<!--")?;
    for (j, line) in lines.iter().enumerate().skip(i) {
        if j > i {
            rest = line.text;
        }
        if let Some(close) = rest.find("-->") {
            return rest[close + 3..]
                .trim()
                .is_empty()
                .then(|| (Block { kind: BlockKind::Comment, span: open.start..line.end() }, j + 1));
        }
    }
    None
}

fn fence(t: &str) -> Option<(char, usize)> {
    let ch = t.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let n = t.bytes().take_while(|&b| b == ch as u8).count();
    (n >= 3).then_some((ch, n))
}

struct Marker {
    ordered: bool,
    number: u64,
    /// The bullet char, or the delimiter (`.`/`)`) for ordered lists.
    ch: u8,
    marker_start: usize,
    marker_end: usize,
    /// Byte offset of the item content in the line.
    content_offset: usize,
    /// Indentation (columns) continuation lines need.
    width: usize,
}

impl Marker {
    fn same_list(&self, other: &Marker) -> bool {
        self.ordered == other.ordered && self.ch == other.ch
    }
}

fn list_marker(line: Line) -> Option<Marker> {
    let indent = line.indent();
    if indent > 3 {
        return None;
    }
    let lead = line.text.len() - line.text.trim_start_matches([' ', '\t']).len();
    let t = &line.text[lead..];
    let b = t.as_bytes();
    let (ordered, number, ch, len) = match b.first()? {
        c @ (b'-' | b'*' | b'+') => (false, 0, *c, 1),
        c if c.is_ascii_digit() => {
            let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
            if digits > 9 {
                return None;
            }
            let d = *b.get(digits)?;
            if !matches!(d, b'.' | b')') {
                return None;
            }
            (true, t[..digits].parse().ok()?, d, digits + 1)
        }
        _ => return None,
    };
    let after = &t[len..];
    if !(after.is_empty() || after.starts_with([' ', '\t'])) {
        return None;
    }
    let spaces = after.bytes().take_while(|&c| c == b' ').count();
    let spaces = if spaces == 0 || spaces > 4 || after.trim().is_empty() { 1 } else { spaces };
    let content_offset = (lead + len + spaces).min(line.text.len());
    Some(Marker {
        ordered,
        number,
        ch,
        marker_start: lead,
        marker_end: lead + len,
        content_offset,
        width: indent + len + spaces,
    })
}

/// Splits a table row into trimmed cell spans, honoring `\|` escapes and
/// optional leading/trailing pipes.
fn split_cells(line: Line) -> Vec<Span> {
    let t = line.text;
    let b = t.as_bytes();
    let mut cells = Vec::new();
    let mut start = 0;
    let mut i = 0;
    let mut in_code = 0usize;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 1,
            b'`' => {
                let n = b[i..].iter().take_while(|&&c| c == b'`').count();
                in_code = if in_code == 0 {
                    n
                } else if in_code == n {
                    0
                } else {
                    in_code
                };
                i += n - 1;
            }
            b'|' if in_code == 0 => {
                cells.push(start..i);
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    cells.push(start..b.len());
    let trim = |r: &Span| {
        let s = &t[r.clone()];
        let lead = s.len() - s.trim_start().len();
        let st = r.start + lead;
        line.start + st..line.start + (st + s.trim().len())
    };
    let mut spans: Vec<Span> = cells.iter().map(trim).collect();
    if t.trim_start().starts_with('|') {
        spans.remove(0);
    }
    if t.trim_end().ends_with('|') && !t.trim_end().ends_with("\\|") && !spans.is_empty() {
        spans.pop();
    }
    spans
}

/// GitHub's `\|` in a table cell is a `|`, in code too, where a
/// backslash otherwise stays.
fn unescape_pipes(inlines: &mut [Inline]) {
    for i in inlines {
        match &mut i.kind {
            InlineKind::Code { code, .. } if code.contains("\\|") => *code = code.replace("\\|", "|"),
            _ => unescape_pipes(i.children_mut()),
        }
    }
}

fn delim_align(cell: &str) -> Option<Align> {
    let left = cell.starts_with(':');
    let right = cell.ends_with(':') && cell.len() > 1;
    let dashes = cell.trim_start_matches(':').trim_end_matches(':');
    if dashes.is_empty() || !dashes.bytes().all(|c| c == b'-') {
        return None;
    }
    Some(match (left, right) {
        (true, true) => Align::Center,
        (true, false) => Align::Left,
        (false, true) => Align::Right,
        _ => Align::None,
    })
}

/// Splits a trailing `{#label}` off a span.
fn split_label(span: Span, src: &str) -> (Span, Option<String>) {
    let t = &src[span.clone()];
    if let Some(open) = t.rfind("{#")
        && t.ends_with('}')
        && let Some((attrs, Some(id), end)) = parse_attrs(t, open)
        && attrs.is_empty()
        && end == t.len()
    {
        let before = t[..open].trim_end();
        return (span.start..span.start + before.len(), Some(id));
    }
    (span, None)
}

/// `after` must be empty or a lone `{#label}`; `None` if it is anything else.
fn trailing_label_all(after: &str) -> Option<Option<String>> {
    let t = after.trim();
    if t.is_empty() {
        return Some(None);
    }
    match parse_attrs(t, 0) {
        Some((attrs, Some(id), end)) if attrs.is_empty() && end == t.len() => Some(Some(id)),
        _ => None,
    }
}

/// Whether `lower` has the tag `<name` (not a longer name) at `p`.
fn tag_at(lower: &str, p: usize, name: &str) -> bool {
    lower.as_bytes()[p..].starts_with(name.as_bytes())
        && lower.as_bytes().get(p + name.len()).is_none_or(|&c| c == b'>' || c == b'/' || c.is_ascii_whitespace())
}

/// Where the list opened before `from` closes (its `</ul>` or `</ol>`),
/// lists inside it passed over.
fn list_close(lower: &str, from: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut p = from;
    while let Some(q) = lower[p..].find('<') {
        let q = p + q;
        if tag_at(lower, q, "<ul") || tag_at(lower, q, "<ol") {
            depth += 1;
        } else if lower[q..].starts_with("</ul>") || lower[q..].starts_with("</ol>") {
            if depth == 0 {
                return Some(q);
            }
            depth -= 1;
        }
        p = q + 1;
    }
    None
}

/// Where in `range` the tag `<name` (or the close tag `</name>`) is,
/// outside any list inside it.
fn top_level(lower: &str, range: Span, name: &str) -> Vec<usize> {
    let mut out = Vec::new();
    let mut p = range.start;
    while let Some(q) = lower[p..range.end].find('<') {
        let q = p + q;
        if tag_at(lower, q, "<ul") || tag_at(lower, q, "<ol") {
            if name == "<ul" || name == "<ol" {
                if tag_at(lower, q, name) {
                    out.push(q);
                }
                p = q + 1;
                continue;
            }
            // Past the list inside, and its close tag.
            match list_close(lower, q + 3) {
                Some(c) if c < range.end => p = c + 5,
                _ => break,
            }
            continue;
        }
        if (name.starts_with("</") && lower[q..].starts_with(name))
            || (!name.starts_with("</") && tag_at(lower, q, name))
        {
            out.push(q);
        }
        p = q + 1;
    }
    out
}

/// The alignment `align="…"` or a `text-align` style sets, among `attrs`.
fn html_align(attrs: &[(String, String)]) -> Option<Align> {
    let align = attrs.iter().find_map(|(k, v)| {
        let v = v.to_ascii_lowercase();
        match k.as_str() {
            "align" => Some(v.trim().to_owned()),
            "style" => {
                let at = v.find("text-align")?;
                let rest = v[at + 10..].trim_start().strip_prefix(':')?;
                Some(rest.split(';').next()?.trim().to_owned())
            }
            _ => None,
        }
    })?;
    match align.as_str() {
        "center" => Some(Align::Center),
        "right" => Some(Align::Right),
        "left" => Some(Align::Left),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocks(s: &str) -> Vec<Block> {
        parse(s).blocks
    }

    fn text_of(inl: &[Inline]) -> String {
        plain_text(inl)
    }

    #[test]
    fn front_matter_is_parsed() {
        let d = parse("---\ntitle: \"Bench\"\nauthor: Me\n---\n# Hi\n");
        let fm = d.front_matter.unwrap();
        assert_eq!(fm.get("title"), Some("Bench"));
        assert_eq!(fm.get("author"), Some("Me"));
        assert_eq!(fm.span, 0..33);
        assert_eq!(d.blocks.len(), 1);
    }

    #[test]
    fn headings_with_labels() {
        let b = blocks("## Results {#sec-results}\n#nope\n# Title ##");
        let BlockKind::Heading { level, content, label, .. } = &b[0].kind else { panic!() };
        assert_eq!((*level, text_of(content).as_str(), label.as_deref()), (2, "Results", Some("sec-results")));
        assert!(matches!(&b[1].kind, BlockKind::Paragraph(_)));
        let BlockKind::Heading { content, .. } = &b[2].kind else { panic!() };
        assert_eq!(text_of(content), "Title");
    }

    #[test]
    fn setext_headings() {
        let src = "Title\n=====\n\nTwo lines\nof it {#sec}\n---\n\nText\n\n---\n\n- a\n  b\n  --";
        let b = blocks(src);
        let heads: Vec<_> = b
            .iter()
            .filter_map(|b| match &b.kind {
                BlockKind::Heading { level, content, label, .. } => {
                    Some((*level, text_of(content), label.clone(), &src[b.span.clone()]))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            heads,
            [
                (1, "Title".to_owned(), None, "Title\n====="),
                (2, "Two lines of it".to_owned(), Some("sec".to_owned()), "Two lines\nof it {#sec}\n---")
            ]
        );
        // After a blank line `---` is still a rule; in a list item it
        // underlines the item's text.
        assert!(matches!(b[3].kind, BlockKind::ThematicBreak));
        let BlockKind::List(l) = &b[4].kind else { panic!("{:?}", b[4].kind) };
        assert!(matches!(&l.items[0].blocks[0].kind, BlockKind::Heading { level: 2, .. }));
        // Indented four columns, or with other characters, it is text.
        for src in ["a\n    ===", "a\n= =", "a\n==-"] {
            assert!(matches!(blocks(src)[0].kind, BlockKind::Paragraph(_)), "{src}");
        }
    }

    #[test]
    fn paragraphs_split_on_blank_lines() {
        let b = blocks("a\nb\n\nc");
        assert_eq!(b.len(), 2);
        assert_eq!(b[0].span, 0..3);
        let BlockKind::Paragraph(inl) = &b[0].kind else { panic!() };
        assert_eq!(text_of(inl), "a b");
    }

    #[test]
    fn fenced_code() {
        let src = "```rust\nfn main() {}\n```\nafter";
        let b = blocks(src);
        let BlockKind::CodeBlock { lang, code, code_span } = &b[0].kind else { panic!() };
        assert_eq!((lang.as_str(), code.as_str()), ("rust", "fn main() {}"));
        assert_eq!(&src[code_span.clone()], "fn main() {}");
        assert_eq!(b.len(), 2);
        let b = blocks("``` c\\+\\+ x\nint\n```\n\n~~~ f&ouml;o\ny\n~~~");
        let langs: Vec<_> = b
            .iter()
            .map(|b| match &b.kind {
                BlockKind::CodeBlock { lang, .. } => lang.as_str(),
                _ => "",
            })
            .collect();
        assert_eq!(langs, ["c++", "föo"]);
    }

    #[test]
    fn math_blocks() {
        let b = blocks("$$\na^2 + b^2 = c^2\n$$ {#eq-pyth}\n\n$$ x $$");
        let BlockKind::MathBlock { math, label } = &b[0].kind else { panic!() };
        assert_eq!((math.as_str(), label.as_deref()), ("a^2 + b^2 = c^2", Some("eq-pyth")));
        let BlockKind::MathBlock { math, .. } = &b[1].kind else { panic!() };
        assert_eq!(math, "x");
    }

    #[test]
    fn containers_nest() {
        let b = blocks("::: theorem Pythagoras {#thm-p}\nText\n::: proof\nObvious.\n:::\n:::\nafter");
        let BlockKind::Container { kind, title, label, blocks, .. } = &b[0].kind else { panic!() };
        assert_eq!(*kind, ContainerKind::Theorem);
        assert_eq!(text_of(title), "Pythagoras");
        assert_eq!(label.as_deref(), Some("thm-p"));
        assert_eq!(blocks.len(), 2);
        assert!(matches!(&blocks[1].kind, BlockKind::Container { kind: ContainerKind::Proof, .. }));
        assert_eq!(b.len(), 2);
    }

    #[test]
    fn unknown_container_is_paragraph() {
        assert!(matches!(&blocks("::: banana\nx\n:::")[0].kind, BlockKind::Paragraph(_)));
    }

    /// Each term's text, then its definitions' text, for checking lists.
    fn def_items(b: &Block) -> Vec<(String, Vec<String>)> {
        let BlockKind::DefList(items) = &b.kind else { panic!("{b:?}") };
        let text = |bs: &[Block]| {
            bs.iter()
                .map(|b| match &b.kind {
                    BlockKind::Paragraph(i) => text_of(i),
                    k => format!("{k:?}"),
                })
                .collect::<Vec<_>>()
                .join("|")
        };
        items.iter().map(|it| (text_of(it.term_inlines()), it.defs.iter().map(|d| text(&d.blocks)).collect())).collect()
    }

    #[test]
    fn definition_lists() {
        let src = "Before.\n\nAPI\n: Application programming interface.\n: Also a *word*.\n\nSLA\n\n:   Service level\n    agreement.\n\n    Its second paragraph.\nlazy\n\nAfter.";
        let b = blocks(src);
        assert_eq!(b.len(), 3, "{b:?}");
        let s = |v: &str| v.to_owned();
        assert_eq!(
            def_items(&b[1]),
            vec![
                (s("API"), vec![s("Application programming interface."), s("Also a word.")]),
                (s("SLA"), vec![s("Service level agreement.|Its second paragraph. lazy")]),
            ]
        );
        assert_eq!(&src[b[1].span.clone()], &src[9..src.len() - 8]);
        let BlockKind::DefList(items) = &b[1].kind else { panic!() };
        assert_eq!(&src[items[0].defs[1].marker.clone()], ": ");
        assert_eq!(&src[items[1].defs[0].marker.clone()], ":   ");

        // Compact, one term after another.
        assert_eq!(def_items(&blocks("a\n: 1\nb\n: 2")[0]), vec![(s("a"), vec![s("1")]), (s("b"), vec![s("2")])]);
        assert_eq!(def_items(&blocks("a\n: 1\nb\n\n: 2")[0]), vec![(s("a"), vec![s("1")]), (s("b"), vec![s("2")])]);
        // Not definitions: a container, `:` without a space, a term two lines long.
        for src in ["a\n::: note\nx\n:::", "a\n:b", "a\nb\n: c", "- a\n: b"] {
            assert!(!blocks(src).iter().any(|b| matches!(b.kind, BlockKind::DefList(_))), "{src}");
        }
    }

    #[test]
    fn reference_links() {
        let src = "See [the docs][Docs], [Docs][] and [docs], not [missing] or [x][nope].\n\n\
                   [docs]: https://d.example \"Title\"\n[DOCS]: https://other.example\n[pic]: <a b.png>\n\n\
                   ![Logo][pic]\n\n```\n[code]: https://no.example\n```\n\nText\n[para]: https://no.example\n\n[code] [para]";
        let b = blocks(src);
        let BlockKind::Paragraph(p) = &b[0].kind else { panic!() };
        let links: Vec<(String, String, String)> = p
            .iter()
            .filter_map(|i| match &i.kind {
                InlineKind::Link { url, children, .. } => {
                    Some((url.clone(), text_of(children), src[i.span.clone()].to_owned()))
                }
                _ => None,
            })
            .collect();
        let s = |a: &str, b: &str, c: &str| (a.to_owned(), b.to_owned(), c.to_owned());
        assert_eq!(
            links,
            [
                s("https://d.example", "the docs", "[the docs][Docs]"),
                s("https://d.example", "Docs", "[Docs][]"),
                s("https://d.example", "docs", "[docs]"),
            ]
        );
        assert!(text_of(p).contains("not [missing] or [x][nope]."), "{}", text_of(p));
        // The definitions are blocks of their own, the first for a label winning.
        assert!(
            matches!(&b[1].kind, BlockKind::LinkDef { label, url } if label == "docs" && url == "https://d.example")
        );
        // Its address read as an inline link's is.
        let d = blocks("[q]\n\n[q]: /s?a=1&amp;b=\\*");
        assert!(matches!(&d[1].kind, BlockKind::LinkDef { url, .. } if url == "/s?a=1&b=*"), "{d:?}");
        assert!(matches!(&b[2].kind, BlockKind::LinkDef { url, .. } if url == "https://other.example"));
        let BlockKind::Figure { image, .. } = &b[4].kind else { panic!("{:?}", b[4]) };
        assert!(matches!(&image.kind, InlineKind::Image { url, alt, .. } if url == "a b.png" && alt == "Logo"));
        // Not definitions: in code, or continuing a paragraph.
        let BlockKind::Paragraph(last) = &b.last().unwrap().kind else { panic!() };
        assert_eq!(text_of(last), "[code] [para]");
        assert!(matches!(&b[6].kind, BlockKind::Paragraph(_)));
    }

    #[test]
    fn details_fold_a_section() {
        let summary = |src: &str| match &blocks(src)[0].kind {
            BlockKind::Container {
                kind: ContainerKind::Details, title, blocks: inner, fence: Fence::Details, ..
            } => Some((plain_text(title), inner.len())),
            _ => None,
        };
        let s = |t: &str, n| Some((t.to_owned(), n));
        assert_eq!(
            summary("<details>\n<summary>How to *install*</summary>\n\nRun it.\n\n- a\n</details>"),
            s("How to install", 2)
        );
        assert_eq!(summary("<details open><summary>Inline</summary>\nBody\n</details>\n\nAfter"), s("Inline", 1));
        assert_eq!(summary("<DETAILS>\nNo summary.\n</DETAILS>"), s("", 1));
        // A nested one closes first.
        let b = blocks("<details>\n<summary>Out</summary>\n<details>\nIn\n</details>\n</details>\nAfter");
        assert_eq!((b.len(), b[0].span.end), (2, 67));
        // Unclosed, or not a details tag: text.
        for src in
            ["<details>\n<summary>x</summary>\nno end", "<detailsx>\n</details>", "<details> trailing\n</details>"]
        {
            assert_eq!(summary(src), None, "{src}");
        }
    }

    #[test]
    fn html_alignment_holds_its_content() {
        // Its alignment, and the kinds of the blocks it holds.
        let aligned = |src: &str| match &blocks(src)[0].kind {
            BlockKind::Aligned { align, blocks: inner } => Some((
                *align,
                inner.iter().map(|b| format!("{:?}", b.kind).split([' ', '(']).next().unwrap().to_owned()).collect(),
            )),
            _ => None,
        };
        let a = |align, kinds: &[&str]| Some((align, kinds.iter().map(|k| k.to_string()).collect::<Vec<_>>()));
        let logo = "<p align=\"center\">\n  <img src=\"logo.png\" width=\"200\">\n</p>\n\nAfter";
        assert_eq!(aligned(logo), a(Align::Center, &["Paragraph"]));
        let b = blocks(logo);
        assert_eq!((b.len(), &logo[b[0].span.clone()]), (2, &logo[..logo.find("\n\n").unwrap()]));
        let BlockKind::Aligned { blocks: inner, .. } = &b[0].kind else { panic!() };
        assert_eq!(&logo[inner[0].span.clone()], "<img src=\"logo.png\" width=\"200\">");
        assert_eq!(aligned("<p align=right>Signed, *me*</p>"), a(Align::Right, &["Paragraph"]));
        assert_eq!(
            aligned("<P ALIGN=\"Center\"><a href=\"x\">a</a>\n<a href=\"y\">b</a></P>"),
            a(Align::Center, &["Paragraph"])
        );
        assert_eq!(
            aligned("<div align=\"center\">\n\n# Title\n\nText\n\n<div>\n</div>\n</div>\nx"),
            a(Align::Center, &["Heading", "Paragraph", "Aligned"])
        );
        assert_eq!(aligned("<div style=\"color: red; text-align: center\">x</div>"), a(Align::Center, &["Paragraph"]));
        // Not aligned: held as it is.
        assert_eq!(aligned("<p>x</p>"), a(Align::None, &["Paragraph"]));
        assert_eq!(aligned("<p align=\"justify\">x</p>"), a(Align::None, &["Paragraph"]));
        assert_eq!(aligned("<div>\n\n- a\n\n</div>"), a(Align::None, &["List"]));
        // <blockquote> is a quote.
        let q = blocks("<blockquote>\n\n# T\n\n> deep\n\n</blockquote>\nAfter");
        let BlockKind::Quote(inner) = &q[0].kind else { panic!("{q:?}") };
        assert!(matches!(inner[0].kind, BlockKind::Heading { .. }) && matches!(inner[1].kind, BlockKind::Quote(_)));
        assert!(matches!(blocks("<blockquote>a\nb</blockquote>")[0].kind, BlockKind::Quote(_)));
        // <center> is a centered <div>.
        assert_eq!(aligned("<center>x</center>"), a(Align::Center, &["Paragraph"]));
        assert_eq!(aligned("<CENTER>\n<center>\n\n# T\n\n</center>\n</CENTER>"), a(Align::Center, &["Aligned"]));
        assert_eq!(aligned("<center align=\"right\">x</center>"), a(Align::Right, &["Paragraph"]));
        // No alignment, unclosed, closed after a blank line: text.
        for src in [
            "<p align=\"center\">\nx",
            "<p align=\"center\">\nx\n\ny</p>",
            "<div align=\"center\">\nno end",
            "<p align=\"center\"></p>",
        ] {
            assert_eq!(aligned(src), None, "{src}");
        }
    }

    #[test]
    fn html_tables_are_tables() {
        let src = "<table>\n  <thead>\n  <tr><th>Name</th><th align=\"right\">Size</th></tr>\n  </thead>\n  <tr><td><b>a</b></td><td>1</td></tr>\n  <tr>\n    <td colspan=\"2\">\n      <img src=\"x.png\">\n    </td>\n  </tr>\n</table>\nAfter";
        let b = blocks(src);
        assert_eq!(b.len(), 2, "{b:?}");
        let BlockKind::Table(t) = &b[0].kind else { panic!("{b:?}") };
        let text = |row: &[Cell]| row.iter().map(|c| plain_text(&c.content)).collect::<Vec<_>>();
        assert_eq!(text(&t.header), ["Name", "Size"]);
        assert_eq!(t.aligns, [Align::None, Align::Right]);
        assert_eq!(text(&t.rows[0]), ["a", "1"]);
        assert!(matches!(t.rows[0][0].content[0].kind, InlineKind::Strong(_)));
        assert_eq!(&src[t.rows[1][0].span.clone()], "<img src=\"x.png\">");
        assert_eq!(t.rows[1][1].merge, Merge::Left);
        assert!(t.html && !t.headless && src[b[0].span.clone()] == src[..src.find("\nAfter").unwrap()]);
        let BlockKind::Table(grid) = &blocks("<table><tr><td>a</td></tr></table>")[0].kind else { panic!() };
        assert!(grid.headless);
        // Rows spanned: the cells below join the one above.
        let spans = "<table>\n<tr><th rowspan=3>A</th><th>B</th><th>C</th></tr>\n<tr><td rowspan=\"2\">x</td><td>1</td><td>2</td></tr>\n<tr><td>3</td><td>4</td></tr>\n<tr><td>5</td><td colspan=2 rowspan=2>y</td></tr>\n<tr><td>6</td></tr>\n</table>";
        let BlockKind::Table(t) = &blocks(spans)[0].kind else { panic!() };
        let merges = |row: &[Cell]| row.iter().map(|c| c.merge).collect::<Vec<_>>();
        assert_eq!(merges(&t.rows[0]), [Merge::None; 3], "a header spans no rows");
        assert_eq!(merges(&t.rows[1]), [Merge::Up, Merge::None, Merge::None]);
        assert_eq!(text(&t.rows[1]), ["", "3", "4"]);
        assert_eq!(merges(&t.rows[3]), [Merge::None, Merge::Up, Merge::Left]);
        // Unclosed, rowless, or holding a table: text.
        for src in
            ["<table>\n<tr><td>a</td></tr>", "<table>\n</table>", "<table><tr><td><table></table></td></tr></table>"]
        {
            assert!(!matches!(blocks(src)[0].kind, BlockKind::Table(_)), "{src}");
        }
    }

    #[test]
    fn html_lists_are_lists() {
        let src = "<ol start=\"3\">\n  <li>One *a*</li>\n  <li>\n    Two\n  </li>\n<li>Three\n</ol>\nAfter";
        let b = blocks(src);
        assert_eq!(b.len(), 2, "{b:?}");
        let BlockKind::List(l) = &b[0].kind else { panic!("{b:?}") };
        assert!(l.ordered && l.tight);
        assert_eq!(l.start, 3);
        let text: Vec<_> = l.items.iter().map(|i| &src[i.blocks[0].span.clone()]).collect();
        assert_eq!(text, ["One *a*", "Two", "Three"]);
        assert_eq!(&src[l.items[0].marker.clone()], "<li>");
        let BlockKind::List(u) = &blocks("<ul><li>a</li><li>b</li></ul>")[0].kind else { panic!() };
        assert!(!u.ordered && u.items.len() == 2);
        // A list in an item is a list in it; its </li> and </ul> are its own.
        let src = "<ul>\n  <li>One\n    <ol>\n      <li>a</li>\n      <li>b<ul><li>c</li></ul></li>\n    </ol>\n    more\n  </li>\n  <li>Two</li>\n</ul>\nAfter";
        let b = blocks(src);
        assert_eq!(b.len(), 2, "{b:?}");
        let BlockKind::List(outer) = &b[0].kind else { panic!("{b:?}") };
        assert_eq!(outer.items.len(), 2);
        let kinds: Vec<_> = outer.items[0].blocks.iter().map(|b| &src[b.span.clone()]).collect();
        assert_eq!(kinds[0], "One");
        assert!(kinds[1].starts_with("<ol>") && kinds[1].ends_with("</ol>"));
        assert_eq!(kinds[2], "more");
        let BlockKind::List(inner) = &outer.items[0].blocks[1].kind else { panic!() };
        assert!(inner.ordered && inner.items.len() == 2);
        assert!(matches!(inner.items[1].blocks[1].kind, BlockKind::List(_)));
        assert_eq!(&src[outer.items[1].blocks[0].span.clone()], "Two");
        // Text after an item's </li>, as typed at the end of its line, is its.
        let typed = "<ul>\n  <li>one</li>X\n  <li>two</li>\n</ul>";
        let BlockKind::List(t) = &blocks(typed)[0].kind else { panic!("{typed}") };
        let BlockKind::Paragraph(p) = &t.items[0].blocks[0].kind else { panic!() };
        // (A line of its own after the tag, so joined by a space.)
        assert_eq!(crate::ast::plain_text(p), "one X");
        // Unclosed, or with text outside the items: text.
        for src in [
            "<ul>\n<li>a",
            "<ul><li>a<ul><li>b</li></li></ul>",
            "<ul>x<li>a</li></ul>",
            "<ul></ul>",
            "<ul><li>a</li></ol>",
        ] {
            assert!(!matches!(blocks(src)[0].kind, BlockKind::List(_)), "{src}");
        }
    }

    #[test]
    fn html_definition_lists() {
        let src = "<dl>\n  <dt><b>rinee</b></dt>\n  <dd>An editor.</dd>\n  <dd>\n    Free.\n  </dd>\n  <dt>Typst<dd>Its engine\n</dl>\nAfter";
        let b = blocks(src);
        assert_eq!(b.len(), 2, "{b:?}");
        let BlockKind::DefList(items) = &b[0].kind else { panic!("{b:?}") };
        assert_eq!(items.len(), 2);
        assert_eq!(&src[items[0].term.span.clone()], "<b>rinee</b>");
        let defs: Vec<_> = items[0].defs.iter().map(|d| &src[d.blocks[0].span.clone()]).collect();
        assert_eq!(defs, ["An editor.", "Free."]);
        assert_eq!(&src[items[0].defs[0].marker.clone()], "<dd>");
        assert_eq!(&src[items[1].defs[0].blocks[0].span.clone()], "Its engine");
        // Unclosed, nested, a definition first, or text outside: text.
        // Letters of more than a byte, anywhere.
        assert!(matches!(blocks("<dl><dt>日</dt><dd>é</dd></dl>")[0].kind, BlockKind::DefList(_)));
        assert!(!matches!(blocks("<dl>\n<sup>é</dl>")[0].kind, BlockKind::DefList(_)));
        for src in
            ["<dl>\n<dt>a", "<dl><dt>a<dl></dl></dt></dl>", "<dl><dd>a</dd></dl>", "<dl>x<dt>a</dt></dl>", "<dl></dl>"]
        {
            assert!(!matches!(blocks(src)[0].kind, BlockKind::DefList(_)), "{src}");
        }
    }

    #[test]
    fn indented_code() {
        let src = "Text\n    not code\n\n    fn a() {\n\n\t  b\n    }\n\nAfter";
        let b = blocks(src);
        assert!(matches!(&b[0].kind, BlockKind::Paragraph(_)));
        let BlockKind::CodeBlock { code, code_span, lang } = &b[1].kind else { panic!("{:?}", b[1].kind) };
        assert_eq!((code.as_str(), lang.as_str()), ("fn a() {\n\n  b\n}", ""));
        assert_eq!(code_span, &b[1].span);
        assert_eq!(&src[code_span.clone()], "    fn a() {\n\n\t  b\n    }");
        assert!(matches!(&b[2].kind, BlockKind::Paragraph(_)));
        // In a list item, counted from the item's text.
        let b = blocks("- item\n\n      code\n\n  para");
        let BlockKind::List(l) = &b[0].kind else { panic!() };
        assert!(matches!(&l.items[0].blocks[1].kind, BlockKind::CodeBlock { code, .. } if code == "code"));
        assert!(matches!(&l.items[0].blocks[2].kind, BlockKind::Paragraph(_)));
    }

    #[test]
    fn html_pre_is_code() {
        for (src, want) in [
            ("<pre>\n  a &lt; b\n    c\n</pre>\nAfter", "  a < b\n    c"),
            ("<pre><code class=\"x\">one</code></pre>", "one"),
            ("<PRE>x\ny</PRE>", "x\ny"),
        ] {
            let b = blocks(src);
            let BlockKind::CodeBlock { code, code_span, .. } = &b[0].kind else { panic!("{src}: {b:?}") };
            assert_eq!(code, want, "{src}");
            assert_eq!(html_escape::decode_html_entities(&src[code_span.clone()]), want);
        }
        assert_eq!(blocks("<pre>\nx\n</pre>\nAfter").len(), 2);
        // Unclosed, or with tags inside: text.
        for src in ["<pre>\nx", "<pre><b>x</b></pre>"] {
            assert!(!matches!(blocks(src)[0].kind, BlockKind::CodeBlock { .. }), "{src}");
        }
    }

    #[test]
    fn html_headings_are_headings() {
        let h = |src: &str| match &blocks(src)[0].kind {
            BlockKind::Heading { level, content, align, label } => {
                Some((*level, plain_text(content), *align, label.clone()))
            }
            _ => None,
        };
        assert_eq!(h("<h1 align=\"center\">My *App*</h1>\n"), Some((1, "My App".into(), Align::Center, None)));
        assert_eq!(h("<H2>Plain</H2>"), Some((2, "Plain".into(), Align::None, None)));
        assert_eq!(h("<h3 style=\"text-align:right\"> R </h3>"), Some((3, "R".into(), Align::Right, None)));
        for src in [
            "<h1>日本</h1x日",
            "<h1 align=\"center\">no close",
            "<h1></h1>",
            "<h7>x</h7>",
            "<h1 align=\"justify\">x</h1>",
            "<h1>a</h2>",
        ] {
            assert_eq!(h(src), None, "{src}");
        }
        assert_eq!(
            crate::outline::title(&crate::block::parse("<h1 align=\"center\">Rinee</h1>\n\nText")).as_deref(),
            Some("Rinee")
        );
    }

    #[test]
    fn github_alerts_are_callouts() {
        let b = blocks("> [!NOTE]\n> Use *this*.\n>\n> Two.\n\nAfter");
        let BlockKind::Container { kind, title, blocks: inner, fence, .. } = &b[0].kind else { panic!("{b:?}") };
        assert!(
            *fence == Fence::Alert && *kind == ContainerKind::Note && title.is_empty() && inner.len() == 2,
            "{b:?}"
        );
        assert_eq!(b[0].span, 0..32);
        // A title and label after it; any case.
        let b = blocks("> [!caution] Hot {#w-hot}\n> Careful.");
        let BlockKind::Container { kind, title, label, .. } = &b[0].kind else { panic!("{b:?}") };
        assert_eq!(
            (*kind, plain_text(title), label.as_deref()),
            (ContainerKind::Caution, "Hot".to_owned(), Some("w-hot"))
        );
        // Not an alert: other names, theorem kinds, not on the first line.
        for src in ["> [!FOO]\n> a", "> [!THEOREM]\n> a", "> a\n> [!NOTE]", "> [NOTE]"] {
            assert!(matches!(blocks(src)[0].kind, BlockKind::Quote(_)), "{src}");
        }
    }

    #[test]
    fn quotes_with_lazy_lines() {
        let src = "> a\nb\n> c\n\nd";
        let b = blocks(src);
        let BlockKind::Quote(inner) = &b[0].kind else { panic!() };
        let BlockKind::Paragraph(inl) = &inner[0].kind else { panic!() };
        assert_eq!(text_of(inl), "a b c");
        assert_eq!(inl[0].span, 2..3);
        assert_eq!(b.len(), 2);
    }

    #[test]
    fn lists() {
        let b = blocks("- a\n- b\n  - c\n- [x] done\n\n1. one\n2. two");
        let BlockKind::List(l) = &b[0].kind else { panic!() };
        assert!(!l.ordered && l.tight);
        assert_eq!(l.items.len(), 3);
        assert!(matches!(&l.items[1].blocks[1].kind, BlockKind::List(_)));
        assert_eq!(l.items[2].task, Some(true));
        let BlockKind::List(o) = &b[1].kind else { panic!() };
        assert!(o.ordered);
        assert_eq!(o.items.len(), 2);
    }

    #[test]
    fn indented_lists_interrupt_paragraphs() {
        // The indented marker's text starts after the indentation too; a
        // letter past ASCII there once split a character.
        for src in ["Intro\n 1. é", "Intro\n  - 日本", "Intro\n - x"] {
            let b = blocks(src);
            assert!(matches!(&b[..], [_, Block { kind: BlockKind::List(_), .. }]), "{src:?}");
        }
        // An empty item, or an ordered one not starting at 1, doesn't.
        assert_eq!(blocks("Intro\n - ").len(), 1);
        assert_eq!(blocks("Intro\n 2. x").len(), 1);
    }

    #[test]
    fn link_definitions_after_headings() {
        let b = blocks("# [Foo]\n[foo]: /url\n> bar\n\n---\n[bar]: /b\n\ntext\n[baz]: /z");
        let BlockKind::Heading { content, .. } = &b[0].kind else { panic!() };
        assert!(matches!(&content[0].kind, InlineKind::Link { url, .. } if url == "/url"));
        assert!(matches!(&b[1].kind, BlockKind::LinkDef { label, .. } if label == "foo"));
        assert!(matches!(&b[4].kind, BlockKind::LinkDef { label, .. } if label == "bar"));
        // After a paragraph's text it is text.
        assert!(matches!(&b[5].kind, BlockKind::Paragraph(_)) && b.len() == 6);
    }

    #[test]
    fn link_definition_urls_on_the_next_line() {
        let src = "[foo]:\n    https://example.com/a/very/long/path\n    \"Title\"\n[bar]:\n\n[foo] [bar]";
        let b = blocks(src);
        assert_eq!(&src[b[0].span.clone()], "[foo]:\n    https://example.com/a/very/long/path\n    \"Title\"");
        // With nothing on the next line, it is text.
        let BlockKind::Paragraph(p) = &b[1].kind else { panic!("{:?}", b[1].kind) };
        assert_eq!(plain_text(p), "[bar]:");
        let BlockKind::Paragraph(p) = &b[2].kind else { panic!() };
        assert!(matches!(&p[0].kind, InlineKind::Link { url, title: Some(t), .. }
            if url == "https://example.com/a/very/long/path" && t == "Title"));
    }

    #[test]
    fn link_definition_titles_on_the_next_line() {
        let src = "[foo]: /foo-url \"foo\"\n[bar]: /bar-url\n  \"bar\"\n[baz]: /baz-url\n\n[foo], [bar], [baz]";
        let b = blocks(src);
        assert_eq!(b.len(), 4, "{b:?}");
        assert_eq!(&src[b[1].span.clone()], "[bar]: /bar-url\n  \"bar\"");
        let BlockKind::Paragraph(p) = &b[3].kind else { panic!() };
        let titles: Vec<_> = p
            .iter()
            .filter_map(|i| match &i.kind {
                InlineKind::Link { title, .. } => Some(title.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(titles, [Some("foo".to_owned()), Some("bar".to_owned()), None]);
    }

    #[test]
    fn code_in_a_quote_has_no_lazy_lines() {
        for (src, rest) in [("> ```\nfoo\n```", 2), (">     foo\n    bar", 1), ("> a\nb", 0)] {
            assert_eq!(blocks(src).len(), 1 + rest, "{src}");
        }
    }

    #[test]
    fn a_rule_ends_a_list() {
        let b = blocks("* Foo\n* * *\n* Bar\n- a\n- - -");
        let kinds: Vec<_> = b.iter().map(|b| std::mem::discriminant(&b.kind)).collect();
        let (list, rule) = (std::mem::discriminant(&b[0].kind), std::mem::discriminant(&BlockKind::ThematicBreak));
        // (`-` after `*` starts another list.)
        assert_eq!(kinds, [list, rule, list, list, rule]);
    }

    #[test]
    fn loose_list() {
        let b = blocks("- a\n\n- b");
        let BlockKind::List(l) = &b[0].kind else { panic!() };
        assert_eq!(l.items.len(), 2);
        assert!(!l.tight);
        let tight = |src: &str| match &blocks(src)[0].kind {
            BlockKind::List(l) => l.tight,
            k => panic!("{k:?}"),
        };
        // A blank line between an item's own blocks makes it loose…
        assert!(!tight("- a\n\n  b\n- c"));
        assert!(!tight("* foo\n  * bar\n\n  baz"));
        // …not one inside a nested item or a code block.
        assert!(tight("- a\n  - b\n\n    c\n- d"));
        assert!(tight("- a\n- ```\n  b\n\n\n  ```\n- c"));
    }

    #[test]
    fn list_item_continuation() {
        let b = blocks("1. first\n   more\n\n   second para\n2. next");
        let BlockKind::List(l) = &b[0].kind else { panic!() };
        assert_eq!(l.items.len(), 2);
        assert_eq!(l.items[0].blocks.len(), 2);
    }

    #[test]
    fn thematic_breaks() {
        let b = blocks("a\n\n---\n\n* * *\n\n<hr>\n<HR/>\n<hr class=\"x\" />\ntext\n<hr>");
        assert!(b[1..6].iter().all(|b| matches!(b.kind, BlockKind::ThematicBreak)), "{b:?}");
        assert!(matches!(b[6].kind, BlockKind::Paragraph(_)), "{b:?}");
        assert!(matches!(b[7].kind, BlockKind::ThematicBreak), "{b:?}");
        // Not alone on its line: text.
        assert!(matches!(blocks("<hr> a")[0].kind, BlockKind::Paragraph(_)));
        assert!(matches!(blocks("<hrx>")[0].kind, BlockKind::Paragraph(_)));
    }

    #[test]
    fn comments() {
        let b = blocks("A\n\n<!-- one -->\n\n<!--\nTwo\n\nlines -->  \n\nB");
        let kinds: Vec<_> = b.iter().map(|b| matches!(b.kind, BlockKind::Comment)).collect();
        assert_eq!(kinds, [false, true, true, false]);
        assert_eq!(b[2].span, 17..38);
        // Unclosed, or with text after it: a paragraph.
        assert!(matches!(blocks("<!-- open\n\nB")[0].kind, BlockKind::Paragraph(_)));
        assert!(matches!(blocks("<!-- a --> b")[0].kind, BlockKind::Paragraph(_)));
    }

    #[test]
    fn tables_of_contents() {
        let b = blocks("# A\n\n[TOC]\n\n [toc] \n\nSee [TOC] here\n\n[TOC]: https://x.org");
        assert!(matches!(b[1].kind, BlockKind::Contents));
        assert!(matches!(b[2].kind, BlockKind::Contents));
        assert!(matches!(b[3].kind, BlockKind::Paragraph(_)));
        assert!(matches!(b[4].kind, BlockKind::LinkDef { .. }));
        assert_eq!(b.len(), 5);
    }

    #[test]
    fn page_breaks() {
        let b = blocks("Cover\n\\newpage\n\n  \\pagebreak  \n\nSee \\newpage here");
        assert!(matches!(b[1].kind, BlockKind::PageBreak));
        assert!(matches!(b[2].kind, BlockKind::PageBreak));
        assert!(matches!(b[3].kind, BlockKind::Paragraph(_)));
        assert_eq!(b.len(), 4);
    }

    #[test]
    fn tables() {
        let src = "| Tool | Word |\n|:-----|----:|\n| Ours | {bg:#d4f7d4}1.2s{/} |\n| A | < |\n: Times {#tbl-speed}\n";
        let b = blocks(src);
        let BlockKind::Table(t) = &b[0].kind else { panic!() };
        assert_eq!(t.aligns, vec![Align::Left, Align::Right]);
        assert_eq!(text_of(&t.header[1].content), "Word");
        assert_eq!(t.rows.len(), 2);
        assert!(matches!(t.rows[0][1].content[0].kind, InlineKind::Color { background: true, .. }));
        assert_eq!(t.rows[1][1].merge, Merge::Left);
        assert_eq!(t.label.as_deref(), Some("tbl-speed"));
        assert_eq!(text_of(t.caption.as_ref().unwrap()), "Times");
        assert_eq!(b.len(), 1);
    }

    #[test]
    fn escaped_pipes_in_table_code() {
        let b = blocks("| a | b |\n|---|---|\n| `x \\| y` | `\\n` |\n\n`p \\| q`");
        let BlockKind::Table(t) = &b[0].kind else { panic!() };
        let code = |c: &Cell| match &c.content[0].kind {
            InlineKind::Code { code, .. } => code.clone(),
            k => panic!("{k:?}"),
        };
        assert_eq!((code(&t.rows[0][0]).as_str(), code(&t.rows[0][1]).as_str()), ("x | y", "\\n"));
        // Outside a table the backslash stays, as in CommonMark.
        let BlockKind::Paragraph(p) = &b[1].kind else { panic!() };
        assert!(matches!(&p[0].kind, InlineKind::Code { code, .. } if code == "p \\| q"));
    }

    #[test]
    fn table_pads_short_rows() {
        let b = blocks("a | b\n--|--\n1 |\n");
        let BlockKind::Table(t) = &b[0].kind else { panic!() };
        assert_eq!(t.rows[0].len(), 2);
    }

    #[test]
    fn figures() {
        let b = blocks("![Speed chart](s.png){#fig-s width=50%}");
        let BlockKind::Figure { label, .. } = &b[0].kind else { panic!() };
        assert_eq!(label.as_deref(), Some("fig-s"));
    }

    #[test]
    fn footnote_definitions() {
        let b = blocks("x[^1]\n\n[^1]: The note.\n    More.\n\nafter");
        let BlockKind::FootnoteDef { id, blocks } = &b[1].kind else { panic!() };
        assert_eq!(id, "1");
        let BlockKind::Paragraph(inl) = &blocks[0].kind else { panic!() };
        assert_eq!(text_of(inl), "The note. More.");
        assert_eq!(b.len(), 3);
    }

    #[test]
    fn block_spans_point_into_source() {
        let src = "# A\n\npara\n\n- x\n";
        for b in blocks(src) {
            assert!(b.span.end <= src.len());
            assert!(!src[b.span.clone()].starts_with('\n'));
        }
    }

    #[test]
    fn every_prefix_parses() {
        let doc = "---\ntitle: Ünïcode\n---\n# Héad {#h}\n\n> quote *é* {red}x{/}\n\n- [ ] task\n  - nested `c`\n\n| a | é |\n|---|:-:|\n| ^ | < |\n: cap {#t}\n\n::: note Title\n$$\nx\n$$ {#eq}\n:::\n\n```py\nprint()\n```\n[^1]: fn\n![i](p){width=1}\n";
        for (i, _) in doc.char_indices() {
            let d = parse(&doc[..i]);
            for b in &d.blocks {
                assert!(b.span.end <= i, "span {:?} past prefix {i}", b.span);
            }
        }
    }

    #[test]
    fn never_panics_on_odd_input() {
        for s in [
            "", "\n", "|", "| a |\n", "- ", "1.", "```", "$$", ":::", ":::note", "> ", "[^", "#", "---", "---\n",
            "* * *", "- [ ]",
        ] {
            let _ = parse(s);
        }
    }
}
