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
    let defs = link_defs(&lines[first..]);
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
            BlockKind::Quote(bs) | BlockKind::FootnoteDef { blocks: bs, .. } => number_notes(bs, n),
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
            .or_else(|| self.container(lines, i))
            .or_else(|| one_line(self.heading(lines[i])))
            .or_else(|| one_line(thematic_break(lines[i])))
            .or_else(|| one_line(page_break(lines[i])))
            .or_else(|| self.quote(lines, i))
            .or_else(|| self.list(lines, i))
            .or_else(|| self.footnote_def(lines, i))
            .or_else(|| self.table(lines, i))
            .or_else(|| self.link_def(lines, i))
            .or_else(|| self.def_list(lines, i))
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

    /// `::: kind Title {#label}` to the `:::` that closes it, or the end of
    /// what holds it; containers nest.
    fn container(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let open = lines[i];
        let l = open.block_start()?;
        let colons = l.text.bytes().take_while(|&c| c == b':').count();
        if colons < 3 {
            return None;
        }
        let rest = l.skip(colons);
        let name = rest.text.trim_start();
        let name_len = name.bytes().take_while(u8::is_ascii_alphabetic).count();
        let kind = ContainerKind::from_name(&name[..name_len])?;
        let title_line = rest.skip(rest.text.len() - name.len() + name_len);
        let (title_span, label) = split_label(title_line.trimmed_span(), self.src);
        let title = self.inlines_of(title_span);
        let mut depth = 0usize;
        let mut close = None;
        for (j, line) in lines.iter().enumerate().skip(i + 1) {
            let t = line.text.trim();
            let c = t.bytes().take_while(|&c| c == b':').count();
            if c < 3 || line.indent() > 3 {
                continue;
            }
            if !t[c..].trim().is_empty() {
                depth += 1;
            } else if depth > 0 {
                depth -= 1;
            } else {
                close = Some(j);
                break;
            }
        }
        let (inner_end, next) = close.map_or((lines.len(), lines.len()), |j| (j, j + 1));
        let blocks = self.blocks(&lines[i + 1..inner_end]);
        let end = lines[next - 1].end();
        let kind = BlockKind::Container { kind, title, label, blocks };
        Some((Block { kind, span: open.start..end }, next))
    }

    /// `[^id]: text`, further lines indented 4 columns or lazy.
    fn footnote_def(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let l = lines[i].block_start()?;
        let r = l.text.strip_prefix("[^")?;
        let id_len = r.bytes().take_while(|&c| inline::is_label_byte(c)).count();
        if id_len == 0 || !r[id_len..].starts_with("]:") {
            return None;
        }
        let first = l.skip(2 + id_len + 2);
        let first = first.skip(first.text.len() - first.text.trim_start().len());
        let (inner, j) = self.indented_body(lines, i, first, |l, _| !l.text.trim_start().starts_with("[^"));
        let span = lines[i].start..inner.last().map_or(lines[i].end(), Line::end);
        let kind = BlockKind::FootnoteDef { id: r[..id_len].to_owned(), blocks: self.blocks(&inner) };
        Some((Block { kind, span }, j))
    }

    /// A link definition, if `defs` took it (so it starts no paragraph).
    fn link_def(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let (label, url, _, used) = link_def_at(lines, i)?;
        let span = lines[i].start..lines[i + used - 1].end();
        self.defs.contains_key(&label).then_some((Block { kind: BlockKind::LinkDef { label, url }, span }, i + used))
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
            || (l.text.starts_with(":::")
                && l.text.trim_start_matches(':').trim_start().starts_with(|c: char| c.is_ascii_alphabetic()))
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

    /// A header row, an alignment row, then rows up to a line that isn't
    /// one; `: Caption {#label}` may follow.
    fn table(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let head = lines[i].block_start()?;
        let delim = lines.get(i + 1)?.block_start()?;
        if !head.text.contains('|') {
            return None;
        }
        let aligns: Vec<Align> =
            split_cells(delim).iter().map(|c| column_align(&self.src[c.clone()])).collect::<Option<_>>()?;
        let header_cells = split_cells(head);
        if aligns.is_empty() || header_cells.len() != aligns.len() {
            return None;
        }
        let cols = aligns.len();
        let header = self.cells(&header_cells, cols, head.end());
        let mut rows = Vec::new();
        let mut j = i + 2;
        let mut end = delim.end();
        while let Some(&l) = lines.get(j).filter(|l| !l.is_blank() && l.text.contains('|') && !self.interrupts(**l)) {
            let l = l.dedent(3);
            rows.push(self.cells(&split_cells(l), cols, l.end()));
            end = l.end();
            j += 1;
        }
        let (mut caption, mut label) = (None, None);
        if let Some(l) = lines.get(j).and_then(Line::block_start).filter(|l| l.text.starts_with(": ")) {
            let (span, lab) = split_label(l.skip(2).trimmed_span(), self.src);
            caption = Some(self.inlines(&[span]));
            label = lab;
            end = l.end();
            j += 1;
        }
        let table = Table { aligns, header, rows, caption, label };
        Some((Block { kind: BlockKind::Table(table), span: lines[i].start..end }, j))
    }

    /// A row's cells, `cols` of them: missing ones empty at `row_end`.
    fn cells(&self, spans: &[Span], cols: usize, row_end: usize) -> Vec<Cell> {
        (0..cols)
            .map(|c| {
                let Some(span) = spans.get(c) else {
                    return Cell { span: row_end..row_end, content: Vec::new(), merge: Merge::None };
                };
                let merge = match &self.src[span.clone()] {
                    "<" => Merge::Left,
                    "^" => Merge::Up,
                    _ => Merge::None,
                };
                let mut content = if merge == Merge::None { self.inlines_of(span.clone()) } else { Vec::new() };
                unescape_pipes(&mut content);
                Cell { span: span.clone(), content, merge }
            })
            .collect()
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

    /// Terms, each followed by one or more `: ` definitions.
    fn def_list(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let mut items = Vec::new();
        let (mut j, mut k) = (i, self.term_at(lines, i)?);
        // After at most a blank line.
        let skip_blank = |j: usize| if lines.get(j).is_some_and(Line::is_blank) { j + 1 } else { j };
        loop {
            let term = self.paragraph(&lines[j..=j], 0).0;
            let mut defs = Vec::new();
            loop {
                let (def, next) = self.definition(lines, k);
                defs.push(def);
                j = next;
                match lines.get(skip_blank(j)) {
                    Some(&l) if def_marker(l).is_some() => k = skip_blank(j),
                    _ => break,
                }
            }
            items.push(DefItem { term, defs });
            let next = skip_blank(j);
            match (next < lines.len()).then(|| self.term_at(lines, next)).flatten() {
                Some(nk) => (j, k) = (next, nk),
                None => break,
            }
        }
        let end = items.last().and_then(|it| it.defs.last()).map_or(lines[i].end(), |d| d.span.end);
        Some((Block { kind: BlockKind::DefList(items), span: lines[i].start..end }, j))
    }

    /// The definition on line `i`, further paragraphs indented 4 spaces, and
    /// the line after it.
    fn definition(&self, lines: &[Line<'a>], i: usize) -> (Definition, usize) {
        let line = lines[i];
        let first = line.skip(def_marker(line).unwrap_or(0));
        let marker = line.start + (line.text.len() - line.text.trim_start().len())..first.start;
        let (inner, j) =
            self.indented_body(lines, i, first, |l, j| def_marker(l).is_none() && self.term_at(lines, j).is_none());
        let span = marker.start..inner.last().map_or(line.end(), Line::end);
        (Definition { span, marker, blocks: self.blocks(&inner) }, j)
    }

    /// What follows `first`, the text on line `i` after a marker: lines
    /// indented 4 columns, blank lines between them, and lazy lines that
    /// `lazy` allows continuing a paragraph. The lines, and the line after.
    fn indented_body(
        &self,
        lines: &[Line<'a>],
        i: usize,
        first: Line<'a>,
        lazy: impl Fn(Line<'a>, usize) -> bool,
    ) -> (Vec<Line<'a>>, usize) {
        let mut inner = vec![first];
        let mut j = i + 1;
        let mut last_blank = false;
        while let Some(&l) = lines.get(j) {
            if l.is_blank() {
                inner.push(l);
            } else if l.indent() >= 4 {
                inner.push(l.dedent(4));
            } else if last_blank || self.interrupts(l) || !lazy(l, j) {
                break;
            } else {
                inner.push(l);
            }
            last_blank = l.is_blank();
            j += 1;
        }
        while inner.len() > 1 && inner.last().is_some_and(Line::is_blank) {
            inner.pop();
            j -= 1;
        }
        (inner, j)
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

/// The document's link definitions, the first for each label: lines
/// `[label]: url` not in code and not continuing a paragraph.
fn link_defs(lines: &[Line]) -> LinkDefs {
    let mut defs = LinkDefs::new();
    let mut fenced: Option<(char, usize)> = None;
    let mut may_start = true;
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let t = line.text.trim_start();
        i += 1;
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
            _ => may_start = line.is_blank() || is_heading(line) || thematic_break(line).is_some(),
        }
    }
    defs
}

/// Whether `line` is a heading.
fn is_heading(line: Line) -> bool {
    line.block_start().is_some_and(|l| {
        let n = l.text.bytes().take_while(|&c| c == b'#').count();
        (1..=6).contains(&n) && (l.text.len() == n || l.text[n..].starts_with([' ', '\t']))
    })
}

/// The definition at line `i`, its title on the next line if not on its
/// own: label, URL, title and the lines it takes.
fn link_def_at(lines: &[Line], i: usize) -> Option<(String, String, Option<String>, usize)> {
    let (label, url, title, used) = link_def(lines[i], lines.get(i + 1).copied())?;
    let next_title = || {
        let t = lines.get(i + used)?.text.trim();
        quoted(t).then(|| inline::unescape(&t[1..t.len() - 1]))
    };
    match title {
        None if let Some(t) = next_title() => Some((label, url, Some(t), used + 1)),
        title => Some((label, url, title, used)),
    }
}

/// Whether `t` is in `"…"`, `'…'` or `(…)`.
fn quoted(t: &str) -> bool {
    let within = |o: char, c: char| t.len() >= 2 && t.starts_with(o) && t.ends_with(c);
    within('"', '"') || within('\'', '\'') || within('(', ')')
}

/// `[label]: url "title"`, the URL on the `next` line if none follows the
/// colon: the label as references match it, the URL, the title and the
/// lines it takes.
fn link_def(line: Line, next: Option<Line>) -> Option<(String, String, Option<String>, usize)> {
    let rest = line.block_start()?.text.strip_prefix('[').filter(|r| !r.starts_with('^'))?;
    let (label, after) = rest.split_once(']')?;
    let mut after = after.strip_prefix(':')?.trim();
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
        Some(parts) => parts,
        None => after.split_once(char::is_whitespace).unwrap_or((after, "")),
    };
    let title = title.trim();
    if !title.is_empty() && !quoted(title) {
        return None;
    }
    let title = (!title.is_empty()).then(|| inline::unescape(&title[1..title.len() - 1]));
    Some((inline::link_label(label), inline::unescape(url), title, used))
}

/// Where a definition's text starts in `line`, if it is one: `:` and a
/// space or tab, indented at most 3 columns.
fn def_marker(line: Line) -> Option<usize> {
    let l = line.block_start()?;
    let rest = l.text.strip_prefix(':')?;
    let ws = rest.len() - rest.trim_start_matches([' ', '\t']).len();
    (ws > 0).then(|| l.start - line.start + 1 + ws)
}

/// A table row's cells, trimmed: split at `|` outside code and not after
/// `\`, without the row's optional outer pipes.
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
                in_code = match in_code {
                    0 => n,
                    m if m == n => 0,
                    m => m,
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
    let mut spans: Vec<Span> =
        cells.into_iter().map(|r| Line { start: line.start + r.start, text: &t[r] }.trimmed_span()).collect();
    if t.trim_start().starts_with('|') {
        spans.remove(0);
    }
    if t.trim_end().ends_with('|') && !t.trim_end().ends_with("\\|") && !spans.is_empty() {
        spans.pop();
    }
    spans
}

/// `---`, `:--`, `--:` or `:-:`: how the column aligns.
fn column_align(cell: &str) -> Option<Align> {
    let dashes = cell.trim_start_matches(':').trim_end_matches(':');
    if dashes.is_empty() || !dashes.bytes().all(|c| c == b'-') {
        return None;
    }
    Some(match (cell.starts_with(':'), cell.len() > 1 && cell.ends_with(':')) {
        (true, true) => Align::Center,
        (true, false) => Align::Left,
        (false, true) => Align::Right,
        (false, false) => Align::None,
    })
}

/// `\|` in a table cell is `|`, in code too, where a backslash otherwise
/// stays.
fn unescape_pipes(inlines: &mut [Inline]) {
    for i in inlines {
        match &mut i.kind {
            InlineKind::Code { code, .. } if code.contains("\\|") => *code = code.replace("\\|", "|"),
            _ => unescape_pipes(i.children_mut()),
        }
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

    fn table(b: &Block) -> &Table {
        let BlockKind::Table(t) = &b.kind else { panic!("{b:?}") };
        t
    }

    #[test]
    fn tables() {
        let src =
            "| Tool | Time |\n|:-----|-----:|\n| `a\\|b` | 1.2s |\n| < | ^ |\n| short |\n: Speeds {#tbl-speed}\nafter";
        let b = blocks(src);
        let t = table(&b[0]);
        assert_eq!(t.aligns, [Align::Left, Align::Right]);
        assert_eq!(text(&t.header[0].content), "Tool");
        assert!(matches!(&t.rows[0][0].content[0].kind, InlineKind::Code { code, .. } if code == "a|b"));
        assert_eq!((t.rows[1][0].merge, t.rows[1][1].merge), (Merge::Left, Merge::Up));
        assert!(t.rows[2][1].content.is_empty() && t.rows[2][1].span.is_empty());
        assert_eq!(text(t.caption.as_ref().unwrap()), "Speeds");
        assert_eq!(t.label.as_deref(), Some("tbl-speed"));
        assert_eq!(&src[b[0].span.clone()], &src[..src.len() - 6]);
        assert!(matches!(b[1].kind, BlockKind::Paragraph(_)));
    }

    #[test]
    fn tables_need_an_alignment_row_as_wide_as_the_header() {
        assert!(matches!(blocks("a | b\n--- | ---")[0].kind, BlockKind::Table(_)));
        assert!(matches!(blocks("a | b\n---")[0].kind, BlockKind::Paragraph(_)));
        assert!(matches!(blocks("a | b\n--- | x")[0].kind, BlockKind::Paragraph(_)));
    }

    fn def_items(b: &Block) -> Vec<(String, Vec<String>)> {
        let BlockKind::DefList(items) = &b.kind else { panic!("{b:?}") };
        let para = |b: &Block| match &b.kind {
            BlockKind::Paragraph(i) => text(i),
            _ => String::new(),
        };
        items
            .iter()
            .map(|it| {
                (
                    para(&it.term),
                    it.defs.iter().map(|d| d.blocks.iter().map(para).collect::<Vec<_>>().join("|")).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn definition_lists() {
        let src = "Rin\n: A language\n: Short\n  lazily\n\nrinc\n\n: Its compiler\n\n    More.\n\nAfter";
        let b = blocks(src);
        assert_eq!(
            def_items(&b[0]),
            [
                ("Rin".to_owned(), vec!["A language".to_owned(), "Short lazily".to_owned()]),
                ("rinc".to_owned(), vec!["Its compiler|More.".to_owned()]),
            ]
        );
        let BlockKind::DefList(items) = &b[0].kind else { panic!() };
        assert_eq!(&src[items[0].defs[0].marker.clone()], ": ");
        assert!(matches!(b[1].kind, BlockKind::Paragraph(_)));
    }

    #[test]
    fn containers() {
        let src = "::: theorem Pythagoras {#thm-p}\n$a^2 + b^2 = c^2$\n\n::: proof\nTrivial.\n:::\n:::\nafter";
        let b = blocks(src);
        let BlockKind::Container { kind, title, label, blocks: inner } = &b[0].kind else { panic!() };
        assert_eq!(
            (*kind, text(title).as_str(), label.as_deref()),
            (ContainerKind::Theorem, "Pythagoras", Some("thm-p"))
        );
        assert!(
            matches!(&inner[1].kind, BlockKind::Container { kind: ContainerKind::Proof, title, .. } if title.is_empty())
        );
        assert_eq!(&src[b[0].span.clone()], &src[..src.len() - 6]);
        assert!(matches!(b[1].kind, BlockKind::Paragraph(_)));
    }

    #[test]
    fn containers_open_to_the_end_and_unknown_kinds_are_text() {
        let b = blocks("text\n::: tip\nopen");
        assert!(
            matches!(&b[1].kind, BlockKind::Container { kind: ContainerKind::Tip, blocks, .. } if blocks.len() == 1)
        );
        assert_eq!(b[1].span.end, 17);
        assert!(matches!(blocks("::: nope\nx\n:::")[0].kind, BlockKind::Paragraph(_)));
    }

    #[test]
    fn footnote_definitions() {
        let src = "See[^a].\n\n[^a]: First\nlazy\n\n    Second.\n[^b]: Next\n\nafter";
        let b = blocks(src);
        let BlockKind::FootnoteDef { id, blocks: inner } = &b[1].kind else { panic!() };
        assert_eq!((id.as_str(), inner.len()), ("a", 2));
        assert_eq!(&src[b[1].span.clone()], "[^a]: First\nlazy\n\n    Second.");
        assert!(matches!(&b[2].kind, BlockKind::FootnoteDef { id, .. } if id == "b"));
        assert_eq!(b.len(), 4);
    }

    #[test]
    fn link_definitions() {
        let src = "[Rin][r] and [site].\n\n[r]: https://rin.example \"Rin\"\n[Site]:\n  <https://a b.example>\n  'Title'\n\n```\n[x]: in-code\n```";
        let b = blocks(src);
        let BlockKind::Paragraph(i) = &b[0].kind else { panic!() };
        assert!(
            matches!(&i[0].kind, InlineKind::Link { url, title, .. } if url == "https://rin.example" && title.as_deref() == Some("Rin"))
        );
        assert!(
            matches!(&i[2].kind, InlineKind::Link { url, title, .. } if url == "https://a b.example" && title.as_deref() == Some("Title"))
        );
        assert!(matches!(&b[1].kind, BlockKind::LinkDef { label, .. } if label == "r"));
        assert_eq!(&src[b[2].span.clone()], "[Site]:\n  <https://a b.example>\n  'Title'");
        assert!(matches!(&b[3].kind, BlockKind::CodeBlock { .. }));
    }

    #[test]
    fn link_definitions_dont_continue_paragraphs() {
        let b = blocks("text\n[a]: b\n\n[a]");
        let BlockKind::Paragraph(i) = &b[1].kind else { panic!() };
        assert_eq!(text(i), "[a]");
        // After a heading, they can start.
        let b = blocks("# H\n[a]: b\n[a]");
        assert!(matches!(&b[1].kind, BlockKind::LinkDef { .. }));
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
