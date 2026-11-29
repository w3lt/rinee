//! Block parsing.
//!
//! The parser works on lines. Blocks that hold blocks strip their prefixes
//! and parse what is left; every line keeps the source offset of its first
//! byte, so spans always point into the original text.

use crate::ast::*;
use crate::inline::{self, LinkDefs};

/// Parses a whole document. Line endings must be `\n`.
pub fn parse(src: &str) -> Document {
    let lines = split_lines(src);
    let (front_matter, first) = front_matter(src, &lines);
    let defs = LinkDefs::new();
    let mut blocks = Parser { src, defs: &defs }.blocks(&lines[first..]);
    number_notes(&mut blocks, &mut 0);
    Document { front_matter, blocks }
}

/// Gives each `^[…]` note its id, `^1`, `^2`, … in reading order.
fn number_notes(blocks: &mut [Block], n: &mut usize) {
    for b in blocks {
        match &mut b.kind {
            BlockKind::Paragraph(i) | BlockKind::Heading { content: i, .. } => number_inline_notes(i, n),
            BlockKind::Figure { image, .. } => number_inline_notes(std::slice::from_mut(image), n),
            BlockKind::Quote(bs) => number_notes(bs, n),
            BlockKind::List(l) => l.items.iter_mut().for_each(|it| number_notes(&mut it.blocks, n)),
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

    /// Indentation in columns, a tab to the next multiple of 4.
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

    /// The line without up to `cols` columns of indentation.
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

    /// The line without its indentation, if that is at most 3 columns: a
    /// block may start on it.
    fn block_start(&self) -> Option<Line<'a>> {
        (self.indent() <= 3).then(|| self.dedent(3))
    }

    /// The span of the text without surrounding whitespace.
    fn trimmed_span(&self) -> Span {
        let start = self.start + self.text.len() - self.text.trim_start().len();
        let end = self.end() - (self.text.len() - self.text.trim_end().len());
        start..end.max(start)
    }
}

fn split_lines(src: &str) -> Vec<Line<'_>> {
    let mut start = 0;
    src.split('\n')
        .map(|text| {
            let line = Line { start, text };
            start += text.len() + 1;
            line
        })
        .collect()
}

/// `---`, `key: value` lines and `---` or `...` opening the document: the
/// front matter and the line after it.
fn front_matter(src: &str, lines: &[Line]) -> (Option<FrontMatter>, usize) {
    if lines.first().is_none_or(|l| l.text.trim_end() != "---") {
        return (None, 0);
    }
    let Some(close) = lines.iter().skip(1).position(|l| matches!(l.text.trim_end(), "---" | "...")) else {
        return (None, 0);
    };
    let close = close + 1;
    let unquote = |v: &str| -> String {
        let quoted = |q: char| v.strip_prefix(q).and_then(|v| v.strip_suffix(q));
        quoted('"').or_else(|| quoted('\'')).unwrap_or(v).to_owned()
    };
    let entries = lines[1..close]
        .iter()
        .filter_map(|l| l.text.split_once(':'))
        .map(|(k, v)| (k.trim(), v.trim()))
        .filter(|(k, _)| !k.is_empty() && !k.starts_with('#'))
        .map(|(k, v)| (k.to_owned(), unquote(v)))
        .collect();
    let span = 0..lines[close].end().min(src.len());
    (Some(FrontMatter { span, entries }), close + 1)
}

struct Parser<'a> {
    src: &'a str,
    defs: &'a LinkDefs,
}

impl<'a> Parser<'a> {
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

    /// The block starting at line `i`, and the line after it.
    fn block(&self, lines: &[Line<'a>], i: usize) -> (Block, usize) {
        let one_line = |b: Option<Block>| b.map(|b| (b, i + 1));
        self.code_block(lines, i)
            .or_else(|| self.math_block(lines, i))
            .or_else(|| one_line(self.heading(lines[i])))
            .or_else(|| one_line(thematic_break(lines[i])))
            .or_else(|| one_line(page_break(lines[i])))
            .or_else(|| self.quote(lines, i))
            .or_else(|| self.list(lines, i))
            .unwrap_or_else(|| self.paragraph(lines, i))
    }

    fn inlines(&self, segments: &[Span]) -> Vec<Inline> {
        inline::parse(self.src, segments, self.defs)
    }

    /// The inlines of a span that may be empty.
    fn inlines_of(&self, span: Span) -> Vec<Inline> {
        if span.is_empty() { Vec::new() } else { self.inlines(&[span]) }
    }

    /// ```` ```lang ```` (or `~~~`) to a fence of the same kind at least as
    /// long, or the end of the document.
    fn code_block(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let open = lines[i];
        let indent = open.indent();
        let l = open.block_start()?;
        let (ch, n) = fence(l.text)?;
        let info = l.text[n..].trim();
        if ch == '`' && info.contains('`') {
            return None;
        }
        let lang = inline::unescape(info.split_whitespace().next().unwrap_or(""));
        let closes = |line: &Line| {
            line.block_start()
                .and_then(|c| fence(c.text).filter(|&(cch, cn)| cch == ch && cn >= n && c.text[cn..].trim().is_empty()))
                .is_some()
        };
        let close = (i + 1..lines.len()).find(|&j| closes(&lines[j]));
        let body: Vec<Line> = lines[i + 1..close.unwrap_or(lines.len())].iter().map(|l| l.dedent(indent)).collect();
        let code = body.iter().map(|l| l.text).collect::<Vec<_>>().join("\n");
        let code_span = match (body.first(), body.last()) {
            (Some(f), Some(l)) => f.start..l.end(),
            _ => open.end()..open.end(),
        };
        let last = close.unwrap_or(lines.len() - 1);
        let kind = BlockKind::CodeBlock { lang, code, code_span };
        Some((Block { kind, span: open.start..lines[last].end() }, last + 1))
    }

    /// `$$ math $$ {#label}` on a line, or `$$` lines around it.
    fn math_block(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let open = lines[i];
        let rest = open.block_start()?.text.strip_prefix("$$")?;
        if let Some(close) = rest.find("$$") {
            let label = lone_label(&rest[close + 2..])?;
            let kind = BlockKind::MathBlock { math: rest[..close].trim().to_owned(), label };
            return Some((Block { kind, span: open.start..open.end() }, i + 1));
        }
        if !rest.trim().is_empty() {
            return None;
        }
        let mut body = Vec::new();
        for (j, line) in lines.iter().enumerate().skip(i + 1) {
            let t = line.text.trim();
            let label = if let Some(after) = t.strip_prefix("$$") {
                lone_label(after)?
            } else if let Some(before) = t.strip_suffix("$$") {
                body.push(before.trim_end());
                None
            } else {
                body.push(line.text);
                continue;
            };
            let kind = BlockKind::MathBlock { math: body.join("\n"), label };
            return Some((Block { kind, span: open.start..line.end() }, j + 1));
        }
        None
    }

    /// `#` to `######`, a space and the title, maybe closed by `#`s and
    /// labelled `{#label}`.
    fn heading(&self, line: Line<'a>) -> Option<Block> {
        let l = line.block_start()?;
        let level = l.text.bytes().take_while(|&c| c == b'#').count();
        let rest = l.skip(level);
        if !(1..=6).contains(&level) || !(rest.text.is_empty() || rest.text.starts_with([' ', '\t'])) {
            return None;
        }
        let mut span = rest.trimmed_span();
        let t = &self.src[span.clone()];
        let without = t.trim_end_matches('#');
        if without.len() < t.len() && (without.is_empty() || without.ends_with([' ', '\t'])) {
            span.end = span.start + without.trim_end().len();
        }
        let (span, label) = split_label(span, self.src);
        let kind = BlockKind::Heading { level: level as u8, content: self.inlines_of(span), label };
        Some(Block { kind, span: line.start..line.end() })
    }

    /// Lines up to a blank one or one starting another block; a figure when
    /// they hold just an image.
    fn paragraph(&self, lines: &[Line<'a>], i: usize) -> (Block, usize) {
        let j = (i + 1..lines.len()).find(|&j| lines[j].is_blank() || self.interrupts(lines[j])).unwrap_or(lines.len());
        let mut segments: Vec<Span> =
            lines[i..j].iter().map(|l| l.start + l.text.len() - l.text.trim_start().len()..l.end()).collect();
        if let Some(last) = segments.last_mut() {
            last.end = last.start + self.src[last.clone()].trim_end().len();
        }
        let inlines = self.inlines(&segments);
        let kind = match inlines.as_slice() {
            [image @ Inline { kind: InlineKind::Image { id, .. }, .. }] => {
                BlockKind::Figure { label: id.clone(), image: image.clone() }
            }
            _ => BlockKind::Paragraph(inlines),
        };
        (Block { kind, span: lines[i].start..lines[j - 1].end() }, j)
    }

    /// Whether `line` starts a block that ends a paragraph.
    fn interrupts(&self, line: Line<'a>) -> bool {
        let Some(l) = line.block_start() else { return false };
        fence(l.text).is_some()
            || l.text.starts_with("$$")
            || self.heading(line).is_some()
            || thematic_break(line).is_some()
            || page_break(line).is_some()
            || l.text.starts_with('>')
            // A list interrupts a paragraph when it starts at 1 and holds text.
            || list_marker(line).is_some_and(|m| (!m.ordered || m.number == 1) && !line.skip(m.content_offset).is_blank())
    }

    /// `> ` before each line; a paragraph's later lines may leave it out,
    /// unless they would continue code.
    fn quote(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let strip = |line: &Line<'a>| {
            let l = line.block_start()?;
            let r = l.text.strip_prefix('>')?;
            Some(l.skip(1 + usize::from(r.starts_with(' '))))
        };
        strip(&lines[i])?;
        let mut inner = Vec::new();
        let mut j = i;
        let mut last_blank = false;
        // Whether it may hold code, which a lazy line can't continue.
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
                inner.push(lines[j]);
            } else {
                break;
            }
            j += 1;
        }
        let kind = BlockKind::Quote(self.blocks(&inner));
        Some((Block { kind, span: lines[i].start..lines[j - 1].end() }, j))
    }

    /// Items with the same kind of marker, blank lines between them allowed.
    fn list(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let first = list_marker(lines[i])?;
        let mut items = Vec::new();
        let mut j = i;
        let mut tight = true;
        let mut blank_before = false;
        // `* * *` is a rule, not an item.
        while let Some(m) = lines.get(j).and_then(|&l| list_marker(l)).filter(|m| m.same_list(&first)) {
            if thematic_break(lines[j]).is_some() {
                break;
            }
            let (item, next, blank_inside, blank_after) = self.list_item(lines, j, &m);
            tight &= !blank_before && !blank_inside;
            items.push(item);
            blank_before = blank_after;
            j = next;
            let k = (j..lines.len()).find(|&k| !lines[k].is_blank()).unwrap_or(lines.len());
            if k > j && lines.get(k).and_then(|&l| list_marker(l)).is_some_and(|n| n.same_list(&first)) {
                blank_before = true;
                j = k;
            }
        }
        let span = lines[i].start..items.last().map_or(lines[i].end(), |it: &ListItem| it.span.end);
        let list = List { ordered: first.ordered, start: first.number, tight, items };
        Some((Block { kind: BlockKind::List(list), span }, j))
    }

    /// The item at line `i`, the line after it, whether a blank line
    /// separates two of its blocks, and whether one follows it.
    fn list_item(&self, lines: &[Line<'a>], i: usize, m: &Marker) -> (ListItem, usize, bool, bool) {
        let line = lines[i];
        let mut first = line.skip(m.content_offset);
        let mut marker = line.start + m.marker_start..line.start + m.marker_end;
        let mut task = None;
        for (pat, done) in [("[ ] ", false), ("[x] ", true), ("[X] ", true)] {
            if first.text.starts_with(pat) || first.text == pat.trim_end() {
                task = Some(done);
                marker.end = first.start + 3;
                first = first.skip(pat.len().min(first.text.len()));
                break;
            }
        }
        let mut inner = vec![first];
        let mut j = i + 1;
        let mut last_blank = first.is_blank();
        while let Some(&l) = lines.get(j) {
            if l.is_blank() || l.indent() >= m.width {
                inner.push(l.dedent(m.width));
                last_blank = l.is_blank();
            } else if !last_blank && !self.interrupts(l) && list_marker(l).is_none() {
                inner.push(l);
            } else {
                break;
            }
            j += 1;
        }
        // Blank lines after it belong to the list, not the item.
        let mut blank_after = false;
        while inner.len() > 1 && inner.last().is_some_and(Line::is_blank) {
            inner.pop();
            j -= 1;
            blank_after = true;
        }
        let end = inner.last().map_or(line.end(), Line::end).max(marker.end);
        let blocks = self.blocks(&inner);
        let blank_inside =
            blocks.windows(2).any(|w| self.src[w[0].span.end..w[1].span.start].matches('\n').count() >= 2);
        (ListItem { span: line.start..end, marker, task, blocks }, j, blank_inside, blank_after)
    }
}

/// A list item's marker on a line.
struct Marker {
    ordered: bool,
    number: u64,
    /// The bullet, or the `.` or `)` after a number.
    ch: u8,
    marker_start: usize,
    marker_end: usize,
    /// Where the item's text starts in the line.
    content_offset: usize,
    /// The indentation, in columns, its further lines need.
    width: usize,
}

impl Marker {
    fn same_list(&self, other: &Marker) -> bool {
        self.ordered == other.ordered && self.ch == other.ch
    }
}

/// `-`, `*` or `+`, or up to 9 digits and `.` or `)`, then a space or the
/// line's end, indented at most 3 columns.
fn list_marker(line: Line) -> Option<Marker> {
    let indent = line.indent();
    if indent > 3 {
        return None;
    }
    let lead = line.text.len() - line.text.trim_start_matches([' ', '\t']).len();
    let t = &line.text[lead..];
    let b = t.as_bytes();
    let (ordered, number, ch, len) = match *b.first()? {
        c @ (b'-' | b'*' | b'+') => (false, 0, c, 1),
        c if c.is_ascii_digit() => {
            let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
            let d = *b.get(digits).filter(|&&d| digits <= 9 && matches!(d, b'.' | b')'))?;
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
    Some(Marker {
        ordered,
        number,
        ch,
        marker_start: lead,
        marker_end: lead + len,
        content_offset: (lead + len + spaces).min(line.text.len()),
        width: indent + len + spaces,
    })
}

/// `---`, `***` or `___`, spaces between allowed.
fn thematic_break(line: Line) -> Option<Block> {
    let mut chars = line.block_start()?.text.chars().filter(|c| !c.is_whitespace());
    let first = chars.next().filter(|c| matches!(c, '-' | '*' | '_'))?;
    let mut n = 1;
    for c in chars {
        if c != first {
            return None;
        }
        n += 1;
    }
    (n >= 3).then(|| Block { kind: BlockKind::ThematicBreak, span: line.start..line.end() })
}

/// `\newpage` on a line of its own.
fn page_break(line: Line) -> Option<Block> {
    (line.block_start()?.text.trim_end() == "\\newpage")
        .then(|| Block { kind: BlockKind::PageBreak, span: line.start..line.end() })
}

/// The fence character and length a code fence starts with.
fn fence(t: &str) -> Option<(char, usize)> {
    let ch = t.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let n = t.bytes().take_while(|&b| b == ch as u8).count();
    (n >= 3).then_some((ch, n))
}

/// A span without a `{#label}` ending it, and the label.
fn split_label(span: Span, src: &str) -> (Span, Option<String>) {
    let t = &src[span.clone()];
    if let Some(open) = t.rfind("{#")
        && let Some((pairs, Some(id), end)) = inline::attrs(t, open)
        && pairs.is_empty()
        && end == t.len()
    {
        return (span.start..span.start + t[..open].trim_end().len(), Some(id));
    }
    (span, None)
}

/// The label `after` holds, if it is blank (`Some(None)`) or a lone
/// `{#label}`; `None` if it is anything else.
fn lone_label(after: &str) -> Option<Option<String>> {
    let t = after.trim();
    if t.is_empty() {
        return Some(None);
    }
    match inline::attrs(t, 0)? {
        (pairs, Some(id), end) if pairs.is_empty() && end == t.len() => Some(Some(id)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocks(s: &str) -> Vec<Block> {
        parse(s).blocks
    }

    fn text(inl: &[Inline]) -> String {
        plain_text(inl)
    }

    #[test]
    fn front_matter() {
        let doc = parse("---\ntitle: \"A: B\"\n# note: skipped\ntoc: true\n---\n# H");
        let fm = doc.front_matter.unwrap();
        assert_eq!(fm.get("title"), Some("A: B"));
        assert_eq!(fm.get("toc"), Some("true"));
        assert_eq!(fm.entries.len(), 2);
        assert_eq!(fm.span, 0..47);
        assert_eq!(doc.blocks.len(), 1);
        assert!(parse("---\nno close").front_matter.is_none());
    }

    #[test]
    fn headings() {
        let b = blocks("# One {#sec-one}\n###### Six ##\n####### seven\n#nospace\n##");
        let BlockKind::Heading { level, content, label } = &b[0].kind else { panic!() };
        assert_eq!((*level, text(content).as_str(), label.as_deref()), (1, "One", Some("sec-one")));
        let BlockKind::Heading { level, content, .. } = &b[1].kind else { panic!() };
        assert_eq!((*level, text(content).as_str()), (6, "Six"));
        assert!(matches!(&b[2].kind, BlockKind::Paragraph(_)));
        assert!(matches!(&b[3].kind, BlockKind::Heading { level: 2, content, .. } if content.is_empty()));
    }

    #[test]
    fn paragraphs() {
        let src = "one\n  two  \n\nthree\n# four";
        let b = blocks(src);
        assert_eq!(b.len(), 3);
        assert_eq!(b[0].span, 0..11);
        let BlockKind::Paragraph(i) = &b[0].kind else { panic!() };
        assert_eq!(text(i), "one two");
        assert!(matches!(b[2].kind, BlockKind::Heading { .. }));
    }

    #[test]
    fn code_blocks() {
        let src = "```rust\nfn a() {}\n\n  b\n````\nafter\n~~~\nopen";
        let b = blocks(src);
        let BlockKind::CodeBlock { lang, code, code_span } = &b[0].kind else { panic!() };
        assert_eq!((lang.as_str(), code.as_str()), ("rust", "fn a() {}\n\n  b"));
        assert_eq!(&src[code_span.clone()], "fn a() {}\n\n  b");
        assert_eq!(&src[b[0].span.clone()], "```rust\nfn a() {}\n\n  b\n````");
        let BlockKind::CodeBlock { code, .. } = &b[2].kind else { panic!() };
        assert_eq!(code, "open");
        let BlockKind::CodeBlock { code, code_span, .. } = &blocks("```")[0].kind else { panic!() };
        assert_eq!((code.as_str(), code_span.clone()), ("", 3..3));
    }

    #[test]
    fn math_blocks() {
        let b = blocks("$$ x^2 $$ {#eq-a}\n\n$$\na\nb\n$$ {#eq-b}\n\n$$\nc $$\n\n$$ y $$ z");
        assert!(
            matches!(&b[0].kind, BlockKind::MathBlock { math, label } if math == "x^2" && label.as_deref() == Some("eq-a"))
        );
        assert!(
            matches!(&b[1].kind, BlockKind::MathBlock { math, label } if math == "a\nb" && label.as_deref() == Some("eq-b"))
        );
        assert!(matches!(&b[2].kind, BlockKind::MathBlock { math, label: None } if math == "c"));
        assert!(matches!(&b[3].kind, BlockKind::Paragraph(_)));
    }

    #[test]
    fn rules_and_page_breaks() {
        let b = blocks("---\n\n* * *\n\n__\n\n\\newpage\n\n\\pagebreak");
        assert!(matches!(b[0].kind, BlockKind::ThematicBreak));
        assert!(matches!(b[1].kind, BlockKind::ThematicBreak));
        assert!(matches!(b[2].kind, BlockKind::Paragraph(_)));
        assert!(matches!(b[3].kind, BlockKind::PageBreak));
        assert!(matches!(b[4].kind, BlockKind::Paragraph(_)));
    }

    #[test]
    fn figures() {
        let b = blocks("![A cat](cat.png){width=50% #fig-cat}\n\n![a](b.png) and text");
        let BlockKind::Figure { image, label } = &b[0].kind else { panic!() };
        assert_eq!(label.as_deref(), Some("fig-cat"));
        assert!(matches!(&image.kind, InlineKind::Image { url, .. } if url == "cat.png"));
        assert!(matches!(b[1].kind, BlockKind::Paragraph(_)));
    }

    fn list(b: &Block) -> &List {
        let BlockKind::List(l) = &b.kind else { panic!("{b:?}") };
        l
    }

    #[test]
    fn quotes_with_lazy_lines() {
        let src = "> a\nb\n> > c\n\nd";
        let b = blocks(src);
        assert_eq!(&src[b[0].span.clone()], "> a\nb\n> > c");
        let BlockKind::Quote(inner) = &b[0].kind else { panic!() };
        let BlockKind::Paragraph(i) = &inner[0].kind else { panic!() };
        assert_eq!(text(i), "a b");
        assert!(matches!(&inner[1].kind, BlockKind::Quote(_)));
        assert!(matches!(&b[1].kind, BlockKind::Paragraph(_)));
    }

    #[test]
    fn code_in_a_quote_has_no_lazy_lines() {
        let b = blocks("> ```\n> code\nafter");
        assert_eq!(b.len(), 2);
    }

    #[test]
    fn lists() {
        let src = "- a\n- [x] b\n  more\n- [ ]\n\n1. one\n2) two";
        let b = blocks(src);
        let l = list(&b[0]);
        assert!(l.tight && !l.ordered);
        assert_eq!(l.items.iter().map(|it| it.task).collect::<Vec<_>>(), [None, Some(true), Some(false)]);
        assert_eq!(&src[l.items[1].marker.clone()], "- [x]");
        assert_eq!(&src[l.items[1].span.clone()], "- [x] b\n  more");
        let l = list(&b[1]);
        assert!(l.ordered && l.start == 1 && l.items.len() == 1);
        assert_eq!(list(&b[2]).items.len(), 1);
    }

    #[test]
    fn loose_lists_and_nesting() {
        let l = blocks("- a\n\n- b\n  - c\n  - d")[0].clone();
        let l = list(&l);
        assert!(!l.tight);
        assert_eq!(l.items.len(), 2);
        let inner = list(&l.items[1].blocks[1]);
        assert!(inner.tight && inner.items.len() == 2);
        assert!(!list(&blocks("- a\n\n  b")[0]).tight);
    }

    #[test]
    fn lists_and_paragraphs() {
        // A list starting at 2 doesn't interrupt a paragraph; at 1 it does.
        assert_eq!(blocks("text\n2. no").len(), 1);
        assert_eq!(blocks("text\n1. yes").len(), 2);
        assert_eq!(blocks("text\n- yes").len(), 2);
        // A rule ends a list.
        let b = blocks("- a\n* * *");
        assert!(matches!(b[1].kind, BlockKind::ThematicBreak));
    }

    #[test]
    fn notes_are_numbered_in_reading_order() {
        let b = blocks("a^[one ^[two]]\n\n# b^[three]");
        let BlockKind::Paragraph(i) = &b[0].kind else { panic!() };
        let InlineKind::Note { id, content } = &i[1].kind else { panic!() };
        assert_eq!(id, "^1");
        assert!(matches!(&content[1].kind, InlineKind::Note { id, .. } if id == "^2"));
        let BlockKind::Heading { content, .. } = &b[1].kind else { panic!() };
        assert!(matches!(&content[1].kind, InlineKind::Note { id, .. } if id == "^3"));
    }
}
