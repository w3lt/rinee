//! Block parsing.
//!
//! The parser works on lines. A block starts at the margin: the start of a
//! line, or of what is left of it once the blocks holding it take their
//! prefixes (`> `, a list item's indentation). Indentation is spaces, and
//! spaces ending a line don't count. Every line keeps the source offset of
//! its first byte, so spans always point into the original text.

use crate::ast::*;
use crate::commands::{Command, Syntax, line_command};
use crate::inline;
use crate::{Diagnostic, MAX_NESTING};

/// The tree of `src`, and what parsing it found wrong, in source order.
/// The tree is still the best reading of the source.
pub(crate) fn parse(src: &str) -> (Document, Vec<Diagnostic>) {
    let lines = split_lines(src);
    let (front_matter, first, mut diagnostics) = front_matter(&lines);
    let parser = Parser { src, diagnostics: Default::default(), depth: Default::default() };
    let blocks = parser.blocks(&lines[first..]);
    diagnostics.extend(parser.diagnostics.into_inner());
    diagnostics.extend(misplaced_sources(&blocks));
    let labels = crate::labels::labels(src, &blocks);
    diagnostics.extend(crate::labels::malformed(src, &blocks));
    diagnostics.extend(crate::formulas::diagnostics(src, &blocks));
    // The first word on a span stands: an unclosed `$$` block is also a
    // `$$` left in text.
    diagnostics.sort_by_key(|d| (d.span.start, d.span.end));
    diagnostics.dedup_by(|later, first| later.span == first.span);
    (Document { front_matter, blocks, labels }, diagnostics)
}

/// An error for each source not declared at the document's start: before
/// any other block, after the front matter.
fn misplaced_sources(blocks: &[Block]) -> Vec<Diagnostic> {
    let first = blocks.iter().take_while(|b| matches!(b.kind, BlockKind::Source(_))).count();
    let mut out = Vec::new();
    let mut placed = |b: &Block, at_start: bool| {
        if matches!(b.kind, BlockKind::Source(_)) && !at_start {
            let d = Diagnostic::error(
                b.span.start..b.span.start + "@source".len(),
                "a source is declared at the document's start",
            );
            out.push(d.help("move it before every other block, after the front matter"));
        }
    };
    for (n, b) in blocks.iter().enumerate() {
        placed(b, n < first);
        each_block(std::slice::from_ref(b), &mut |inner| {
            if !std::ptr::eq(inner, b) {
                placed(inner, false);
            }
        });
    }
    out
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

    /// The line without the spaces ending it: what marker lines compare.
    fn marker(&self) -> &'a str {
        self.text.trim_end()
    }

    /// How many spaces start it.
    fn indent(&self) -> usize {
        self.text.bytes().take_while(|&c| c == b' ').count()
    }

    /// The line without up to `n` spaces starting it.
    fn dedent(&self, n: usize) -> Line<'a> {
        self.skip(self.indent().min(n))
    }

    fn skip(&self, bytes: usize) -> Line<'a> {
        Line { start: self.start + bytes, text: &self.text[bytes..] }
    }

    /// Whether it starts at the margin, where a block may start.
    fn at_margin(&self) -> bool {
        !self.text.starts_with(' ')
    }

    /// The span of the text without surrounding whitespace.
    fn trimmed_span(&self) -> Span {
        let start = self.start + self.text.len() - self.text.trim_start().len();
        let end = self.end() - (self.text.len() - self.text.trim_end().len());
        start..end.max(start)
    }
}

/// A line command's arguments, as [`Parser::line_call`] reads them.
struct LineCall {
    /// Every argument, in order, with its source range.
    args: Vec<Arg>,
    /// Source range of `@name(`.
    opening: Span,
    /// Source range of what follows the closing `)` on its line, without
    /// the spaces ending it: empty if nothing does, or nothing closes.
    after: Span,
    /// Just past the closing `)`, or the end of the last line read.
    end: usize,
    /// The line after the call.
    next: usize,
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

/// `---`, `key: value` lines and `---` opening the document: the front
/// matter, the line after it, and what is wrong with its lines. A value is
/// taken as written; blank lines are allowed.
fn front_matter(lines: &[Line]) -> (Option<FrontMatter>, usize, Vec<Diagnostic>) {
    if lines[0].marker() != "---" {
        return (None, 0, Vec::new());
    }
    let Some(close) = lines.iter().skip(1).position(|l| l.marker() == "---").map(|c| c + 1) else {
        return (None, 0, Vec::new());
    };
    let mut entries: Vec<Entry> = Vec::new();
    let mut keys = std::collections::HashSet::new();
    let mut diagnostics = Vec::new();
    for l in lines[1..close].iter().filter(|l| !l.is_blank()) {
        let line = l.start..l.start + l.marker().len();
        let Some((key, value)) = l.marker().split_once(':') else {
            diagnostics.push(Diagnostic::error(line, "a front matter line is `key: value`"));
            continue;
        };
        let key_span = l.start..l.start + key.len();
        if key.is_empty() || !key.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-') {
            let d = Diagnostic::error(key_span, "a front matter key is lower-case letters, digits and `-`");
            diagnostics.push(d.help("write `key: value`, the key at the start of the line"));
            continue;
        }
        let value = match value.strip_prefix(' ') {
            Some(v) if !v.starts_with(char::is_whitespace) => v,
            _ if value.is_empty() => value,
            _ => {
                let d = Diagnostic::error(line, format!("`{key}:` is followed by one space, then the value"));
                diagnostics.push(d.help(format!("write `{key}: {}`", value.trim())));
                continue;
            }
        };
        if !keys.insert(key) {
            let d = Diagnostic::error(key_span, format!("`{key}` is set already"));
            diagnostics.push(d.help("set each key once"));
            continue;
        }
        let start = l.start + l.marker().len() - value.len();
        entries.push(Entry { key: key.to_owned(), value: value.to_owned(), value_span: start..start + value.len() });
    }
    (Some(FrontMatter { span: 0..lines[close].end(), entries }), close + 1, diagnostics)
}

struct Parser<'a> {
    src: &'a str,
    /// What is wrong with the blocks parsed. Only a parse that is kept
    /// reports, so nothing tried and dropped (as `interrupts` tries)
    /// adds any.
    diagnostics: std::cell::RefCell<Vec<Diagnostic>>,
    /// How many blocks hold the lines being parsed.
    depth: std::cell::Cell<usize>,
}

impl<'a> Parser<'a> {
    fn report(&self, d: Diagnostic) {
        self.diagnostics.borrow_mut().push(d);
    }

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

    /// The blocks of `lines`, which a block holds.
    fn nested(&self, lines: &[Line<'a>]) -> Vec<Block> {
        self.depth.set(self.depth.get() + 1);
        let blocks = self.blocks(lines);
        self.depth.set(self.depth.get() - 1);
        blocks
    }

    /// The block starting at line `i`, and the line after it.
    fn block(&self, lines: &[Line<'a>], i: usize) -> (Block, usize) {
        let one_line = |b: Option<Block>| b.map(|b| (b, i + 1));
        // Blocks that hold blocks, which may not nest deeper.
        let nests = self.depth.get() < MAX_NESTING;
        let started = || {
            self.code_block(lines, i)
                .or_else(|| self.source(lines, i))
                .or_else(|| self.figure(lines, i))
                .or_else(|| self.math_block(lines, i))
                .or_else(|| nests.then(|| self.container(lines, i)).flatten())
                .or_else(|| one_line(self.heading(lines[i])))
                .or_else(|| one_line(thematic_break(lines[i])))
                .or_else(|| one_line(page_break(lines[i])))
                .or_else(|| one_line(self.references(lines[i])))
                .or_else(|| nests.then(|| self.quote(lines, i)).flatten())
                .or_else(|| nests.then(|| self.list(lines, i)).flatten())
                .or_else(|| nests.then(|| self.footnote_def(lines, i)).flatten())
                .or_else(|| self.table(lines, i))
                .or_else(|| nests.then(|| self.def_list(lines, i)).flatten())
                .or_else(|| (!nests && self.would_hold(lines, i)).then(|| self.too_deep(lines, i)))
        };
        lines[i].at_margin().then(started).flatten().unwrap_or_else(|| {
            if lines[i].at_margin() && lines[i].marker().starts_with(":::") {
                self.report(stray_container(lines[i]));
            }
            self.paragraph(lines, i)
        })
    }

    /// Whether a block that holds blocks starts at line `i`.
    fn would_hold(&self, lines: &[Line<'a>], i: usize) -> bool {
        let line = lines[i];
        self.container_head(line).is_some()
            || quote_line(line).is_some()
            || list_marker(line).is_some()
            || footnote_head(line).is_some()
            || self.is_term(lines, i)
    }

    /// A block nested too deep, from line `i` to a blank line: an error,
    /// and its lines read as a paragraph of text, markers and all.
    fn too_deep(&self, lines: &[Line<'a>], i: usize) -> (Block, usize) {
        let j = (i + 1..lines.len()).find(|&j| lines[j].is_blank()).unwrap_or(lines.len());
        let d = Diagnostic::error(lines[i].trimmed_span(), format!("blocks nest at most {MAX_NESTING} deep"))
            .help("what nests deeper is read as text");
        self.report(d);
        let segments: Vec<Span> = lines[i..j].iter().map(Line::trimmed_span).collect();
        let kind = BlockKind::Paragraph(self.inlines(&segments));
        (Block { kind, span: lines[i].start..lines[j - 1].end() }, j)
    }

    fn inlines(&self, segments: &[Span]) -> Vec<Inline> {
        let (inlines, diagnostics) = inline::parse(self.src, segments);
        diagnostics.into_iter().for_each(|d| self.report(d));
        inlines
    }

    /// The inlines of a span that may be empty.
    fn inlines_of(&self, span: Span) -> Vec<Inline> {
        if span.is_empty() { Vec::new() } else { self.inlines(&[span]) }
    }

    /// `@source(id, key=value, …)` from line `i` to the line its `)` ends,
    /// holding no blank line.
    fn source(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let command = line_command(lines[i].text).filter(|c| c.syntax == Syntax::Declaration)?;
        let call = self.line_call(lines, i, command);
        let after = &self.src[call.after.clone()];
        if !after.trim().is_empty() {
            let at = call.after.end - after.trim_start().len()..call.after.end;
            self.report(Diagnostic::error(at, "nothing may follow a `@source(…)` on its line"));
        }
        let mut args = call.args.into_iter();
        let (id, id_span) = match args.next() {
            Some(Arg { key: None, value: Value { kind: ValueKind::Name(id), span }, .. }) => (id, span),
            first => {
                let at = first.map_or(call.opening, |a| a.span);
                self.report(Diagnostic::error(at.clone(), "a source starts with its id: `@source(id, …)`"));
                (String::new(), at.start..at.start)
            }
        };
        let mut fields: Vec<Arg> = Vec::new();
        for arg in args {
            match &arg.key {
                None => self.report(Diagnostic::error(arg.span.clone(), "a source's field is `key=value`")),
                Some(k) if fields.iter().any(|f| f.key.as_ref() == Some(k)) => self.report(
                    Diagnostic::error(arg.span.clone(), format!("`{k}` is set twice")).help("set each field once"),
                ),
                Some(_) => fields.push(arg),
            }
        }
        let source = Source { id, id_span, fields };
        Some((Block { kind: BlockKind::Source(source), span: lines[i].start..call.end }, call.next))
    }

    /// `@img("path", key=value, …)` from line `i` to the line its `)` ends,
    /// holding no blank line, then maybe ` {#label}`.
    fn figure(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let command = line_command(lines[i].text).filter(|c| c.syntax == Syntax::Figure)?;
        let call = self.line_call(lines, i, command);
        let after = &self.src[call.after.clone()];
        let (label, end) = match lone_label(after) {
            Some(label) => (label, call.after.end),
            None => {
                let at = call.after.end - after.trim_start().len()..call.after.end;
                let d = Diagnostic::error(at, "after an `@img(…)`, only a label may follow");
                self.report(d.help("write `@img(…)`, or `@img(…) {#label}`"));
                (None, call.end)
            }
        };
        let mut diagnostics = Vec::new();
        let figure = crate::figures::figure(call.args, &call.opening, label, &mut diagnostics);
        diagnostics.into_iter().for_each(|d| self.report(d));
        Some((Block { kind: BlockKind::Figure(figure), span: lines[i].start..end }, call.next))
    }

    /// The arguments of `command`, which starts line `i`, to the `)` that
    /// closes them, on lines up to a blank one.
    fn line_call(&self, lines: &[Line<'a>], i: usize, command: &Command) -> LineCall {
        let open = 1 + command.name.len();
        // Its lines, up to a blank one: read twice as many each time, until
        // they close the call cleanly or none is left. Reading stops at the
        // `)`, so lines after it change nothing, and a call is read in time
        // of its own length. One closed past an error, as something in it
        // ran out of lines, may close elsewhere with more of them.
        let held = |j: usize| j < lines.len() && !lines[j].is_blank();
        let mut last = i + 1;
        let (text, map, parsed) = loop {
            let segments: Vec<Span> = lines[i..last].iter().map(|l| l.start..l.end()).collect();
            let text = segments.iter().map(|s| &self.src[s.clone()]).collect::<Vec<_>>().join("\n");
            let parsed = crate::args::parse(&text, open, false);
            if (parsed.end.is_some() && parsed.diagnostics.is_empty()) || !held(last) {
                break (text, inline::Mapper::new(&segments), parsed);
            }
            let more = 2 * (last - i);
            while last < i + more && held(last) {
                last += 1;
            }
        };
        let report = |d: Diagnostic| self.report(Diagnostic { span: map.span(&d.span), ..d });
        parsed.diagnostics.into_iter().for_each(report);
        let opening = lines[i].start..lines[i].start + open + 1;
        let mut args: Vec<Arg> = parsed.groups.into_iter().flatten().collect();
        args.iter_mut().for_each(|a| map.arg(a));
        match parsed.end {
            Some(end) => {
                let line_end = text[end..].find('\n').map_or(text.len(), |e| end + e);
                let rest = text[end..line_end].trim_end();
                LineCall {
                    args,
                    opening,
                    after: map.span(&(end..end + rest.len())),
                    end: map.end(end),
                    next: i + text[..end].matches('\n').count() + 1,
                }
            }
            None => {
                let d = Diagnostic::error(opening.clone(), format!("`@{}(` isn't closed", command.name));
                self.report(d.help("end it with `)`, before any blank line"));
                let end = lines[last - 1].end();
                LineCall { args, opening, after: end..end, end, next: last }
            }
        }
    }

    /// `@references()` alone on `line`.
    fn references(&self, line: Line<'a>) -> Option<Block> {
        line_command(line.text).filter(|c| c.syntax == Syntax::Nothing)?;
        if line.marker() != "@references()" {
            let d = Diagnostic::error(line.trimmed_span(), "`@references()` takes nothing, on a line of its own");
            self.report(d.help("write `@references()` where the list goes"));
        }
        Some(Block { kind: BlockKind::References, span: line.trimmed_span() })
    }

    /// Three or more backticks and the language, one word, to a line of as
    /// many backticks, or the end of what holds it.
    fn code_block(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let open = lines[i];
        let n = fence(open.text)?;
        let lang = &open.marker()[n..];
        if lang.contains(|c: char| c == '`' || c.is_whitespace()) {
            return None;
        }
        let close = (i + 1..lines.len()).find(|&j| lines[j].marker().len() == n && fence(lines[j].text) == Some(n));
        let body = &lines[i + 1..close.unwrap_or(lines.len())];
        let code = body.iter().map(|l| l.text).collect::<Vec<_>>().join("\n");
        let code_span = match (body.first(), body.last()) {
            (Some(f), Some(l)) => f.start..l.end(),
            _ => open.end()..open.end(),
        };
        let last = close.unwrap_or(lines.len() - 1);
        if close.is_none() {
            let fence = "`".repeat(n);
            self.report(
                Diagnostic::error(open.start..open.start + open.marker().len(), "this code block isn't closed")
                    .help(format!("end it with `{fence}` on a line of its own")),
            );
        }
        let kind = BlockKind::CodeBlock { lang: lang.to_owned(), code, code_span };
        Some((Block { kind, span: open.start..lines[last].end() }, last + 1))
    }

    /// `$$` on a line, the formula's lines, and `$$` or `$$ {#label}`.
    fn math_block(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        if lines[i].marker() != "$$" {
            return None;
        }
        // The first line starting with `$$` closes it; one with more than a
        // label after the `$$` is reported, as is a formula never closed,
        // which runs to the end of what holds it.
        let close = (i + 1..lines.len()).find(|&j| lines[j].text.starts_with("$$"));
        let label = match close.map(|j| (j, lone_label(&lines[j].marker()[2..]))) {
            Some((_, Some(label))) => label,
            Some((j, None)) => {
                let line = lines[j].start..lines[j].start + lines[j].marker().len();
                self.report(
                    Diagnostic::error(line, "after the closing `$$`, only a label may follow")
                        .help("write `$$`, or `$$ {#label}`"),
                );
                None
            }
            None => {
                self.report(
                    Diagnostic::error(lines[i].start..lines[i].start + 2, "this formula isn't closed")
                        .help("end it with `$$` on a line of its own"),
                );
                None
            }
        };
        let j = close.unwrap_or(lines.len());
        let body = &lines[i + 1..j];
        let math = body.iter().map(|l| l.text).collect::<Vec<_>>().join("\n");
        let formula = crate::math::parse(&math, crate::math::Mode::Display);
        let spans = body.iter().map(|l| l.start..l.end()).collect();
        let kind = BlockKind::MathBlock { math, lines: spans, label, formula };
        let last = close.unwrap_or(lines.len() - 1);
        Some((Block { kind, span: lines[i].start..lines[last].end() }, last + 1))
    }

    /// `::: kind Title {#label}` to the `:::` that closes it, or the end of
    /// what holds it; containers nest.
    fn container(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let (kind, title_span, label) = self.container_head(lines[i])?;
        let mut depth = 0usize;
        let close = (i + 1..lines.len()).find(|&j| {
            if self.container_head(lines[j]).is_some() {
                depth += 1;
            } else if lines[j].marker() == ":::" {
                if depth == 0 {
                    return true;
                }
                depth -= 1;
            }
            false
        });
        let (inner_end, next) = close.map_or((lines.len(), lines.len()), |j| (j, j + 1));
        if close.is_none() {
            let head = lines[i].start..lines[i].start + lines[i].marker().len();
            self.report(
                Diagnostic::error(head, format!("this `::: {}` isn't closed", kind.name()))
                    .help("end it with `:::` on a line of its own"),
            );
        }
        let blocks = self.nested(&lines[i + 1..inner_end]);
        let kind = BlockKind::Container { kind, title: self.inlines_of(title_span), label, blocks };
        Some((Block { kind, span: lines[i].start..lines[next - 1].end() }, next))
    }

    /// `::: kind`, then a space and the title: the kind, the title's span
    /// and its label.
    fn container_head(&self, line: Line<'a>) -> Option<(ContainerKind, Span, Option<String>)> {
        let rest = line.text.strip_prefix("::: ")?;
        let name_len = rest.bytes().take_while(u8::is_ascii_lowercase).count();
        let kind = ContainerKind::from_name(&rest[..name_len])?;
        let after = line.skip(4 + name_len);
        if !(after.text.is_empty() || after.text.starts_with(' ')) {
            return None;
        }
        let (title, label) = split_label(after.trimmed_span(), self.src);
        Some((kind, title, label))
    }

    /// `[^id]: text`, further lines indented 4 spaces.
    fn footnote_def(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let (id, first) = footnote_head(lines[i])?;
        let (inner, j) = indented_body(lines, i, first, 4);
        let span = lines[i].start..inner.last().map_or(lines[i].end(), Line::end);
        let kind = BlockKind::FootnoteDef { id: id.to_owned(), blocks: self.nested(&inner) };
        Some((Block { kind, span }, j))
    }

    /// `#` to `######`, then a space and the title, maybe labelled
    /// `{#label}`; or the `#`s alone.
    fn heading(&self, line: Line<'a>) -> Option<Block> {
        let level = line.text.bytes().take_while(|&c| c == b'#').count();
        let rest = line.skip(level);
        if !(1..=6).contains(&level) || !(rest.marker().is_empty() || rest.text.starts_with(' ')) {
            return None;
        }
        let (span, label) = split_label(rest.trimmed_span(), self.src);
        let kind = BlockKind::Heading { level: level as u8, content: self.inlines_of(span), label };
        Some(Block { kind, span: line.start..line.end() })
    }

    /// Lines up to a blank one or one starting a block.
    fn paragraph(&self, lines: &[Line<'a>], i: usize) -> (Block, usize) {
        let j = (i + 1..lines.len()).find(|&j| lines[j].is_blank() || self.interrupts(lines[j])).unwrap_or(lines.len());
        let segments: Vec<Span> = lines[i..j].iter().map(Line::trimmed_span).collect();
        let kind = BlockKind::Paragraph(self.inlines(&segments));
        (Block { kind, span: lines[i].start..lines[j - 1].end() }, j)
    }

    /// Whether `line` starts a block that ends a paragraph: any block that
    /// starts on one line.
    fn interrupts(&self, line: Line<'a>) -> bool {
        line.at_margin()
            && (fence(line.text).is_some()
                || line.marker() == "$$"
                || line.marker().starts_with(":::")
                || line_command(line.text).is_some()
                || self.heading(line).is_some()
                || thematic_break(line).is_some()
                || page_break(line).is_some()
                || quote_line(line).is_some()
                || list_marker(line).is_some()
                || footnote_head(line).is_some())
    }

    /// `> ` before each line (`>` alone on an empty one).
    fn quote(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        quote_line(lines[i])?;
        let inner: Vec<Line> = lines[i..].iter().map_while(|&l| quote_line(l)).collect();
        let j = i + inner.len();
        let kind = BlockKind::Quote(self.nested(&inner));
        Some((Block { kind, span: lines[i].start..lines[j - 1].end() }, j))
    }

    /// A header row, an alignment row, then rows as wide; `: Caption
    /// {#label}` may follow. Rows start and end with `|`.
    fn table(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let header_cells = row_cells(lines[i])?;
        let aligns: Vec<Align> =
            row_cells(*lines.get(i + 1)?)?.iter().map(|c| column_align(&self.src[c.clone()])).collect::<Option<_>>()?;
        if header_cells.len() != aligns.len() {
            let row = lines[i + 1];
            self.report(Diagnostic::error(
                row.start..row.start + row.marker().len(),
                format!("this row has {} cells; the header has {}", aligns.len(), header_cells.len()),
            ));
            return None;
        }
        let header = self.cells(&header_cells);
        let mut rows = Vec::new();
        let mut j = i + 2;
        while let Some(cells) = lines.get(j).and_then(|&l| row_cells(l)).filter(|c| c.len() == aligns.len()) {
            rows.push(self.cells(&cells));
            j += 1;
        }
        // A row that isn't one of the table's ends it, but meant to be one.
        if let Some(&l) = lines.get(j).filter(|l| l.text.starts_with('|')) {
            let what = match row_cells(l) {
                Some(cells) => format!("this row has {} cells; the table has {}", cells.len(), aligns.len()),
                None => "a table row starts and ends with `|`".to_owned(),
            };
            self.report(Diagnostic::error(l.start..l.start + l.marker().len(), what));
        }
        let mut end = lines[j - 1].end();
        let (mut caption, mut label) = (None, None);
        if let Some(l) = lines.get(j).filter(|l| l.text.starts_with(": ")) {
            let (span, lab) = split_label(l.skip(2).trimmed_span(), self.src);
            caption = Some(self.inlines_of(span));
            label = lab;
            end = l.end();
            j += 1;
        }
        let table = Table { aligns, header, rows, caption, label };
        Some((Block { kind: BlockKind::Table(table), span: lines[i].start..end }, j))
    }

    fn cells(&self, spans: &[Span]) -> Vec<Cell> {
        spans
            .iter()
            .map(|span| {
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

    /// Whether line `i` is a term: a line of text with a definition right
    /// under it.
    fn is_term(&self, lines: &[Line<'a>], i: usize) -> bool {
        let line = lines[i];
        !line.is_blank()
            && line.at_margin()
            && def_marker(line).is_none()
            && !self.interrupts(line)
            && lines.get(i + 1).is_some_and(|&l| def_marker(l).is_some())
    }

    /// Terms, each followed by one or more `: ` definitions.
    fn def_list(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        if !self.is_term(lines, i) {
            return None;
        }
        let mut items = Vec::new();
        let mut j = i;
        loop {
            let term = self.paragraph(&lines[j..=j], 0).0;
            let mut defs = Vec::new();
            j += 1;
            while lines.get(j).is_some_and(|&l| def_marker(l).is_some()) {
                let (def, next) = self.definition(lines, j);
                defs.push(def);
                j = next;
            }
            items.push(DefItem { term, defs });
            match (j..lines.len()).find(|&k| !lines[k].is_blank()) {
                Some(next) if self.is_term(lines, next) => j = next,
                _ => break,
            }
        }
        let end = items.last().and_then(|it| it.defs.last()).map_or(lines[i].end(), |d| d.span.end);
        Some((Block { kind: BlockKind::DefList(items), span: lines[i].start..end }, j))
    }

    /// The definition on line `i`, further lines indented 4 spaces, and the
    /// line after it.
    fn definition(&self, lines: &[Line<'a>], i: usize) -> (Definition, usize) {
        let line = lines[i];
        let first = line.skip(2);
        let (inner, j) = indented_body(lines, i, first, 4);
        let span = line.start..inner.last().map_or(line.end(), Line::end);
        (Definition { span, marker: line.start..first.start, blocks: self.nested(&inner) }, j)
    }

    /// Items of one kind, bullets or numbers, blank lines between them
    /// allowed.
    fn list(&self, lines: &[Line<'a>], i: usize) -> Option<(Block, usize)> {
        let first = list_marker(lines[i])?;
        let mut items = Vec::new();
        let mut j = i;
        let mut tight = true;
        let mut blank_before = false;
        while let Some(m) = lines.get(j).and_then(|&l| list_marker(l)).filter(|m| m.ordered == first.ordered) {
            let (item, next, blank_inside) = self.list_item(lines, j, &m);
            tight &= !blank_before && !blank_inside;
            items.push(item);
            blank_before = false;
            j = next;
            let k = (j..lines.len()).find(|&k| !lines[k].is_blank()).unwrap_or(lines.len());
            if k > j && lines.get(k).and_then(|&l| list_marker(l)).is_some_and(|n| n.ordered == first.ordered) {
                blank_before = true;
                j = k;
            }
        }
        let span = lines[i].start..items.last().map_or(lines[i].end(), |it: &ListItem| it.span.end);
        let list = List { ordered: first.ordered, start: first.number, tight, items };
        Some((Block { kind: BlockKind::List(list), span }, j))
    }

    /// The item at line `i`, the line after it, and whether a blank line
    /// separates two of its blocks.
    fn list_item(&self, lines: &[Line<'a>], i: usize, m: &Marker) -> (ListItem, usize, bool) {
        let line = lines[i];
        let mut first = line.skip(m.width.min(line.text.len()));
        let mut marker = line.start..line.start + m.width - 1;
        let mut task = None;
        for (pat, done) in [("[ ]", false), ("[x]", true)] {
            if first.text.strip_prefix(pat).is_some_and(|r| r.is_empty() || r.starts_with(' ')) {
                task = Some(done);
                marker.end = first.start + 3;
                first = first.skip((pat.len() + 1).min(first.text.len()));
                break;
            }
        }
        let (inner, j) = indented_body(lines, i, first, m.width);
        let end = inner.last().map_or(line.end(), Line::end).max(marker.end);
        let blocks = self.nested(&inner);
        let blank_inside =
            blocks.windows(2).any(|w| self.src[w[0].span.end..w[1].span.start].matches('\n').count() >= 2);
        (ListItem { span: line.start..end, marker, task, blocks }, j, blank_inside)
    }
}

/// `first`, the text after a marker on line `i`, and the lines after it
/// indented `width` spaces, blank lines between them: the lines, without
/// that indentation, and the line after the last.
fn indented_body<'a>(lines: &[Line<'a>], i: usize, first: Line<'a>, width: usize) -> (Vec<Line<'a>>, usize) {
    let mut inner = vec![first];
    let mut j = i + 1;
    while let Some(&l) = lines.get(j).filter(|l| l.is_blank() || l.indent() >= width) {
        inner.push(l.dedent(width));
        j += 1;
    }
    while inner.len() > 1 && inner.last().is_some_and(Line::is_blank) {
        inner.pop();
        j -= 1;
    }
    (inner, j)
}

/// What a quote line holds: after `> `, or nothing after a lone `>`.
fn quote_line(line: Line) -> Option<Line> {
    if line.marker() == ">" {
        return Some(line.skip(line.text.len()));
    }
    line.text.starts_with("> ").then(|| line.skip(2))
}

/// `[^id]: ` starting a line: the id and the text after it.
fn footnote_head(line: Line<'_>) -> Option<(&str, Line<'_>)> {
    let r = line.text.strip_prefix("[^")?;
    let id_len = r.bytes().take_while(|&c| inline::is_label_byte(c)).count();
    if id_len == 0 || !r[id_len..].starts_with("]: ") {
        return None;
    }
    Some((&r[..id_len], line.skip(2 + id_len + 3)))
}

/// Where a definition's text starts in `line`, if it is one: after `: `.
fn def_marker(line: Line) -> Option<usize> {
    line.text.starts_with(": ").then_some(2)
}

/// A table row's cells, trimmed: between the `|` starting and ending the
/// line, split at `|` outside code and not after `\`.
fn row_cells(line: Line) -> Option<Vec<Span>> {
    let t = line.marker();
    if !t.starts_with('|') || !t.ends_with('|') || t.len() < 2 || t.ends_with("\\|") {
        return None;
    }
    let b = t.as_bytes();
    let mut cells = Vec::new();
    let mut start = 1;
    let mut i = 1;
    let mut in_code = 0usize;
    while i < b.len() - 1 {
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
    cells.push(start..b.len() - 1);
    Some(cells.into_iter().map(|r| Line { start: line.start + r.start, text: &t[r] }.trimmed_span()).collect())
}

/// `---`, `:-:` or `--:` (dashes as many as you like): how the column
/// aligns.
fn column_align(cell: &str) -> Option<Align> {
    let (centered, rest) = match cell.strip_prefix(':') {
        Some(r) => (true, r.strip_suffix(':')?),
        None => (false, cell),
    };
    let (right, dashes) = match rest.strip_suffix(':') {
        Some(d) if !centered => (true, d),
        _ => (false, rest),
    };
    if dashes.is_empty() || !dashes.bytes().all(|c| c == b'-') {
        return None;
    }
    Some(match (centered, right) {
        (true, _) => Align::Center,
        (false, true) => Align::Right,
        (false, false) => Align::Left,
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

/// A list item's marker starting a line.
struct Marker {
    ordered: bool,
    number: u64,
    /// The marker and the space after it: the indentation further lines need.
    width: usize,
}

/// `- `, or up to 9 digits, `.` and a space; or the marker alone on the line.
fn list_marker(line: Line) -> Option<Marker> {
    let b = line.text.as_bytes();
    let (ordered, number, len) = match *b.first()? {
        b'-' => (false, 0, 1),
        c if c.is_ascii_digit() => {
            let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
            if digits > 9 || b.get(digits) != Some(&b'.') {
                return None;
            }
            (true, line.text[..digits].parse().ok()?, digits + 1)
        }
        _ => return None,
    };
    let after = &line.text[len..];
    (after.starts_with(' ') || after.trim_end().is_empty()).then_some(Marker { ordered, number, width: len + 1 })
}

/// What is wrong with a `:::` line that opens no block and closes none.
fn stray_container(line: Line) -> Diagnostic {
    let span = line.start..line.start + line.marker().len();
    let rest = line.marker()[3..].trim_start();
    if rest.is_empty() {
        return Diagnostic::error(span, "this `:::` closes nothing")
            .help("remove it, or open a block above with `::: kind`");
    }
    let name: String = rest.chars().take_while(|c| !c.is_whitespace()).collect();
    let kinds: Vec<&str> = ContainerKind::ALL.iter().map(|k| k.name()).collect();
    let help = match ContainerKind::from_name(&name) {
        Some(kind) => format!("write `::: {}`", kind.name()),
        None => format!("the blocks are {}", kinds.join(", ")),
    };
    Diagnostic::error(span, format!("there is no `::: {name}` block")).help(help)
}

/// `---` on a line of its own.
fn thematic_break(line: Line) -> Option<Block> {
    (line.marker() == "---").then(|| Block { kind: BlockKind::ThematicBreak, span: line.start..line.end() })
}

/// `\newpage` on a line of its own.
fn page_break(line: Line) -> Option<Block> {
    (line.marker() == "\\newpage").then(|| Block { kind: BlockKind::PageBreak, span: line.start..line.end() })
}

/// How many backticks open a code block on `t`: three or more.
fn fence(t: &str) -> Option<usize> {
    let n = t.bytes().take_while(|&b| b == b'`').count();
    (n >= 3).then_some(n)
}

/// A span without a `{#label}` ending it, and the label.
fn split_label(span: Span, src: &str) -> (Span, Option<String>) {
    let t = &src[span.clone()];
    if let Some(open) = t.rfind("{#")
        && let Some((id, end)) = inline::braced_label(t, open)
        && end == t.len()
    {
        return (span.start..span.start + t[..open].trim_end().len(), Some(id));
    }
    (span, None)
}

/// The label `after` holds: `Some(None)` if it is empty, `Some(label)` if it
/// is a space and `{#label}`, and `None` if it is anything else.
fn lone_label(after: &str) -> Option<Option<String>> {
    if after.is_empty() {
        return Some(None);
    }
    let t = after.strip_prefix(' ')?;
    let (id, end) = inline::braced_label(t, 0)?;
    (end == t.len()).then_some(Some(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocks(s: &str) -> Vec<Block> {
        parse(s).0.blocks
    }

    fn text(inl: &[Inline]) -> String {
        plain_text(inl)
    }

    fn kinds(s: &str) -> Vec<&'static str> {
        blocks(s)
            .iter()
            .map(|b| match b.kind {
                BlockKind::Paragraph(_) => "p",
                BlockKind::Heading { .. } => "h",
                BlockKind::Figure(_) => "fig",
                BlockKind::CodeBlock { .. } => "code",
                BlockKind::MathBlock { .. } => "math",
                BlockKind::Quote(_) => "quote",
                BlockKind::List(_) => "list",
                BlockKind::DefList(_) => "defs",
                BlockKind::Table(_) => "table",
                BlockKind::Container { .. } => "box",
                BlockKind::FootnoteDef { .. } => "note",
                BlockKind::ThematicBreak => "rule",
                BlockKind::PageBreak => "page",
                BlockKind::Source(_) => "source",
                BlockKind::References => "refs",
            })
            .collect()
    }

    /// Each error in `src`: the source it is at, and what it says.
    fn errors(src: &str) -> Vec<(&str, String)> {
        parse(src).1.into_iter().map(|d| (&src[d.span.clone()], d.message)).collect()
    }

    #[test]
    fn sources_are_declared_at_the_start() {
        let src = "---\ntitle: T\n---\n@source(knuth84, type=book,\n  title=\"The TeXbook\", year=1984)\n\
                   @source(ams, type=report, title=@format(A *study*))\n\n# Intro\n\nText.";
        assert_eq!(kinds(src), ["source", "source", "h", "p"]);
        let (doc, diagnostics) = parse(src);
        assert!(diagnostics.is_empty(), "{:?}", diagnostics);
        let BlockKind::Source(s) = &doc.blocks[0].kind else { panic!() };
        assert_eq!((s.id.as_str(), &src[s.id_span.clone()]), ("knuth84", "knuth84"));
        let fields: Vec<&str> = s.fields.iter().map(|f| &src[f.span.clone()]).collect();
        assert_eq!(fields, ["type=book", "title=\"The TeXbook\"", "year=1984"]);
        assert_eq!(
            &src[doc.blocks[0].span.clone()],
            "@source(knuth84, type=book,\n  title=\"The TeXbook\", year=1984)"
        );
        let BlockKind::Source(s) = &doc.blocks[1].kind else { panic!() };
        let ValueKind::Format(title) = &s.fields[1].value.kind else { panic!() };
        assert_eq!(&src[title[1].span.clone()], "*study*");
    }

    #[test]
    fn the_references_stand_alone() {
        assert_eq!(kinds("Text\n@references()\n\n@references(x)"), ["p", "refs", "refs"]);
        assert_eq!(
            errors("@references(x)\n\nSee @references()."),
            [
                ("@references(x)", "`@references()` takes nothing, on a line of its own".into()),
                ("@references", "`@references()` is a block of its own".into()),
            ]
        );
    }

    #[test]
    fn sources_elsewhere_or_malformed_are_errors() {
        let src = "Text.\n@source(a, type=book)\n\n> @source(b, type=book)\n\nSee @source(c).";
        assert_eq!(kinds(src), ["p", "source", "quote", "p"], "a source line ends a paragraph");
        assert_eq!(
            errors(src),
            [
                ("@source", "a source is declared at the document's start".into()),
                ("@source", "a source is declared at the document's start".into()),
                ("@source", "`@source(…)` is a block of its own".into()),
            ]
        );
        assert_eq!(
            errors("@source(type=book, \"x\", year=1, year=2) and\n@source(b, title=\"open\n\n# H"),
            [
                ("type=book", "a source starts with its id: `@source(id, …)`".into()),
                ("\"x\"", "a source's field is `key=value`".into()),
                ("year=2", "`year` is set twice".into()),
                ("and", "nothing may follow a `@source(…)` on its line".into()),
                ("@source(", "`@source(` isn't closed".into()),
                ("\"", "this string isn't closed on its line".into()),
            ]
        );
    }

    #[test]
    fn front_matter() {
        let (doc, _) = parse("---\ntitle: \"A: B\"\ntoc: true\nempty:\nno-space:x\n# note: a\n---\n# H");
        let fm = doc.front_matter.unwrap();
        assert_eq!(fm.get("title"), Some("\"A: B\""));
        assert_eq!(fm.get("toc"), Some("true"));
        assert_eq!(fm.get("empty"), Some(""));
        assert_eq!(fm.entries.len(), 3);
        let toc = fm.entry("toc").unwrap();
        assert_eq!(&"---\ntitle: \"A: B\"\ntoc: true"[toc.value_span.clone()], "true");
        assert_eq!(fm.span, 0..59);
        assert_eq!(doc.blocks.len(), 1);
        assert!(parse("---\nno close").0.front_matter.is_none());
        assert!(parse("---\na: b\n...\n").0.front_matter.is_none());
    }

    #[test]
    fn front_matter_lines_that_are_not_key_value_are_errors() {
        let src = "---\ntitle: A\n\nno-space:x\n# note: a\nTitle: B\ntitle: C\nwide:  x\njust words\n---\nText";
        let (doc, diagnostics) = parse(src);
        let found: Vec<(&str, &str)> = diagnostics.iter().map(|d| (&src[d.span.clone()], d.message.as_str())).collect();
        assert_eq!(
            found,
            [
                ("no-space:x", "`no-space:` is followed by one space, then the value"),
                ("# note", "a front matter key is lower-case letters, digits and `-`"),
                ("Title", "a front matter key is lower-case letters, digits and `-`"),
                ("title", "`title` is set already"),
                ("wide:  x", "`wide:` is followed by one space, then the value"),
                ("just words", "a front matter line is `key: value`"),
            ]
        );
        // The first value stands.
        assert_eq!(doc.front_matter.unwrap().get("title"), Some("A"));
    }

    #[test]
    fn front_matter_keys_are_checked_once_each() {
        // Each key was compared with every key before it.
        let keys: String = (0..100_000).map(|i| format!("key{i:08}: x\n")).collect();
        let src = format!("---\n{keys}key00000007: y\n---\n");
        let t = std::time::Instant::now();
        let (doc, diagnostics) = parse(&src);
        assert!(t.elapsed() < std::time::Duration::from_secs(5), "{:?}", t.elapsed());
        assert_eq!(doc.front_matter.unwrap().entries.len(), 100_000);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].message, "`key00000007` is set already");
    }

    #[test]
    fn headings() {
        let b = blocks("# One {#sec-one}\n###### Six ##\n####### seven\n\n#nospace\n\n##\n\n # indented");
        let BlockKind::Heading { level, content, label } = &b[0].kind else { panic!() };
        assert_eq!((*level, text(content).as_str(), label.as_deref()), (1, "One", Some("sec-one")));
        let BlockKind::Heading { level, content, .. } = &b[1].kind else { panic!() };
        assert_eq!((*level, text(content).as_str()), (6, "Six ##"));
        assert_eq!(kinds("####### seven\n\n#nospace\n\n##\n\n # indented"), ["p", "p", "h", "p"]);
    }

    #[test]
    fn paragraphs() {
        let src = "one\n  two  \n\nthree\n# four";
        let b = blocks(src);
        assert_eq!(b.len(), 3);
        assert_eq!(b[0].span, 0..11);
        let BlockKind::Paragraph(i) = &b[0].kind else { panic!() };
        assert_eq!(text(i), "one two");
        assert_eq!(kinds("text\n- item\ntext\n> q\ntext\n[^a]: n"), ["p", "list", "p", "quote", "p", "note"]);
        assert_eq!(kinds("text\n2. item"), ["p", "list"]);
    }

    #[test]
    fn code_blocks() {
        let src = "```rust\nfn a() {}\n\n  b\n````\n```\nafter\n```\nopen";
        let b = blocks(src);
        let BlockKind::CodeBlock { lang, code, code_span } = &b[0].kind else { panic!() };
        assert_eq!((lang.as_str(), code.as_str()), ("rust", "fn a() {}\n\n  b\n````"));
        assert_eq!(&src[code_span.clone()], "fn a() {}\n\n  b\n````");
        assert_eq!(&src[b[0].span.clone()], "```rust\nfn a() {}\n\n  b\n````\n```");
        let BlockKind::CodeBlock { code, .. } = &b[2].kind else { panic!() };
        assert_eq!(code, "open");
        let BlockKind::CodeBlock { code, code_span, .. } = &blocks("```")[0].kind else { panic!() };
        assert_eq!((code.as_str(), code_span.clone()), ("", 3..3));
        assert_eq!(kinds("~~~\nx\n~~~\n\n ```\nx"), ["p", "p"]);
        assert_eq!(kinds("``` rust\nx\n```"), ["p", "code"]);
    }

    #[test]
    fn math_blocks() {
        let b = blocks("$$\nx^2\n$$\n\n$$\na\nb\n$$ {#eq-b}");
        assert!(matches!(&b[0].kind, BlockKind::MathBlock { math, label: None, .. } if math == "x^2"));
        assert!(
            matches!(&b[1].kind, BlockKind::MathBlock { math, label, .. } if math == "a\nb" && label.as_deref() == Some("eq-b"))
        );
        assert_eq!(kinds("$$ x^2 $$"), ["p"]);
        // Unclosed, or closed with more than a label: still a formula, and
        // an error.
        assert_eq!(kinds("$$\nc $$"), ["math"]);
        assert_eq!(kinds("$$\nc\n$$ z"), ["math"]);
    }

    #[test]
    fn rules_and_page_breaks() {
        assert_eq!(
            kinds("---\n\n***\n\n___\n\n- - -\n\n\\newpage\n\n\\pagebreak"),
            ["rule", "p", "p", "list", "page", "p"]
        );
    }

    fn figure(b: &Block) -> &Figure {
        let BlockKind::Figure(f) = &b.kind else { panic!("{b:?}") };
        f
    }

    #[test]
    fn figures() {
        let src = "@img(\"cat.png\")\n\n@img(\"a \\\"b\\\".png\", caption=\"A cat\", width=\"50%\", height=\"4cm\") {#fig-cat}\n\n\
                   @img(\"d.png\",\n     caption=@format(A *dog*)) {#fig-dog}\nafter";
        let b = blocks(src);
        assert_eq!(kinds(src), ["fig", "fig", "fig", "p"]);
        assert_eq!(errors(src), []);
        let f = figure(&b[0]);
        assert_eq!((f.path.as_str(), &src[f.path_span.clone()]), ("cat.png", "\"cat.png\""));
        assert_eq!((&f.caption, &f.width, &f.height, &f.label), (&None, &None, &None, &None));
        let f = figure(&b[1]);
        assert_eq!(f.path, "a \"b\".png");
        assert!(
            matches!(&f.caption, Some(Caption::Text { text, span }) if text == "A cat" && src[span.clone()] == *"\"A cat\"")
        );
        let sizes = [&f.width, &f.height].map(|s| s.as_ref().map(|s| (s.value.as_str(), &src[s.span.clone()])));
        assert_eq!(sizes, [Some(("50%", "\"50%\"")), Some(("4cm", "\"4cm\""))]);
        assert_eq!(f.label.as_deref(), Some("fig-cat"));
        assert!(src[b[1].span.clone()].ends_with(" {#fig-cat}"));
        let f = figure(&b[2]);
        assert_eq!(text(f.caption_inlines()), "A dog");
        assert_eq!(&src[b[2].span.clone()], "@img(\"d.png\",\n     caption=@format(A *dog*)) {#fig-dog}");
    }

    #[test]
    fn figures_one_after_another_are_each_read_alone() {
        // Each read every line after it, up to a blank one.
        let n = 30_000;
        let src = "@img(\"a.png\")\n".repeat(n);
        let t = std::time::Instant::now();
        let a = crate::analyze(src.as_str());
        assert!(t.elapsed() < std::time::Duration::from_secs(5), "{:?}", t.elapsed());
        assert_eq!((a.document().blocks.len(), a.diagnostics().len()), (n, 0));
    }

    #[test]
    fn a_figure_is_read_to_its_close_past_a_line_closing_nothing() {
        // Its first line alone seems closed: the `)` in the code, as
        // `@format(` isn't, closing nothing.
        let src = "@img(\"a.png\", caption=@format(`))`\ntext))";
        let a = crate::analyze(src);
        assert_eq!(a.diagnostics().len(), 0, "{:?}", a.diagnostics());
        let BlockKind::Figure(f) = &a.document().blocks[0].kind else { panic!() };
        assert!(f.caption.is_some());
    }

    #[test]
    fn figures_stand_wherever_a_block_may() {
        let src = "- @img(\"a.png\") {#a}\n\n> @img(\"b.png\",\n> caption=\"B\")\n\nText\n@img(\"c.png\")";
        let (doc, diagnostics) = parse(src);
        assert_eq!(diagnostics, []);
        let BlockKind::Quote(inner) = &doc.blocks[1].kind else { panic!() };
        let f = figure(&inner[0]);
        assert_eq!(&src[f.path_span.clone()], "\"b.png\"");
        assert!(matches!(&f.caption, Some(Caption::Text { span, .. }) if src[span.clone()] == *"\"B\""));
        assert_eq!(figure(&list(&doc.blocks[0]).items[0].blocks[0]).label.as_deref(), Some("a"));
        // A line starting with it ends a paragraph.
        assert_eq!(kinds(src), ["list", "quote", "p", "fig"]);
        // In text, it is no block.
        assert_eq!(kinds("See @img(\"a.png\")."), ["p"]);
        assert_eq!(crate::analyze("See @img(\"a.png\").").diagnostics()[0].message, "`@img(…)` is a block of its own");
    }

    #[test]
    fn a_figure_is_written_as_its_arguments_say() {
        let cases: &[(&str, &[(&str, &str)])] = &[
            ("@img()", &[("@img(", "an image starts with its path")]),
            ("@img(\"\")", &[("\"\"", "an image's path names its file")]),
            ("@img(a.png)", &[("a.png", "an image starts with its path")]),
            ("@img(\"a.png\", \"b\")", &[("\"b\"", "after its path, an image takes `key=value`")]),
            ("@img(\"a.png\", alt=\"b\")", &[("alt=\"b\"", "an image has no `alt`")]),
            ("@img(\"a.png\", width=\"1cm\", width=\"2cm\")", &[("width=\"2cm\"", "`width` is set twice")]),
            ("@img(\"a.png\", width=50)", &[("50", "`width` is a string")]),
            ("@img(\"a.png\", caption=b)", &[("b", "a caption is a string or `@format(…)`")]),
            ("@img(\"a.png\", caption=\" \")", &[("\" \"", "a caption holds text")]),
            ("@img(\"a.png\", caption=@format( ))", &[("@format( )", "a caption holds text")]),
            ("@img(\"a.png\", caption=@format(See @ref(x)))", &[("@ref(x)", "a caption refers to nothing")]),
            ("@img(\"a.png\"){#a}", &[("{#a}", "after an `@img(…)`, only a label may follow")]),
            ("@img(\"a.png\") and more", &[("and more", "after an `@img(…)`, only a label may follow")]),
            ("@img(\"a.png\") { #a}", &[("{ #a}", "after an `@img(…)`, only a label may follow")]),
            ("@img(\"a.png\",\n\nnext", &[("@img(", "`@img(` isn't closed")]),
        ];
        for (src, expected) in cases {
            let found: Vec<(&str, String)> =
                errors(src).into_iter().filter(|(_, m)| !m.starts_with("expected")).collect();
            let expected: Vec<(&str, String)> = expected.iter().map(|&(at, m)| (at, m.to_owned())).collect();
            assert_eq!(found, expected, "{src}");
            // Still a figure, numbered while it is written.
            assert_eq!(kinds(src)[0], "fig", "{src}");
        }
    }

    fn list(b: &Block) -> &List {
        let BlockKind::List(l) = &b.kind else { panic!("{b:?}") };
        l
    }

    #[test]
    fn quotes_need_a_marker_on_every_line() {
        let src = "> a\n>\n> > c\nd";
        let b = blocks(src);
        assert_eq!(&src[b[0].span.clone()], "> a\n>\n> > c");
        let BlockKind::Quote(inner) = &b[0].kind else { panic!() };
        assert!(matches!(&inner[0].kind, BlockKind::Paragraph(_)));
        assert!(matches!(&inner[1].kind, BlockKind::Quote(_)));
        assert!(matches!(&b[1].kind, BlockKind::Paragraph(_)));
        assert_eq!(kinds(">no space"), ["p"]);
    }

    #[test]
    fn lists() {
        let src = "- a\n- [x] b\n  more\n- [ ]\n\n1. one\n2. two\n\n* star\n+ plus\n1) paren";
        let b = blocks(src);
        let l = list(&b[0]);
        assert!(l.tight && !l.ordered);
        assert_eq!(l.items.iter().map(|it| it.task).collect::<Vec<_>>(), [None, Some(true), Some(false)]);
        assert_eq!(&src[l.items[1].marker.clone()], "- [x]");
        assert_eq!(&src[l.items[1].span.clone()], "- [x] b\n  more");
        let l = list(&b[1]);
        assert!(l.ordered && l.start == 1 && l.items.len() == 2);
        assert_eq!(kinds("* star\n+ plus\n1) paren\n- [X] big"), ["p", "list"]);
    }

    #[test]
    fn list_items_take_only_indented_lines() {
        let b = blocks("- a\nlazy\n- b\n   deeper");
        assert_eq!(list(&b[0]).items.len(), 1);
        assert!(matches!(b[1].kind, BlockKind::Paragraph(_)));
        let l = list(&b[2]);
        let BlockKind::Paragraph(i) = &l.items[0].blocks[0].kind else { panic!() };
        assert_eq!(text(i), "b deeper");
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
        assert!(list(&blocks("- a\n- b\n\nafter")[0]).tight);
    }

    fn table(b: &Block) -> &Table {
        let BlockKind::Table(t) = &b.kind else { panic!("{b:?}") };
        t
    }

    #[test]
    fn tables() {
        let src = "| Tool | Time |\n|------|-----:|\n| `a\\|b` | 1.2s |\n| < | ^ |\n: Speeds {#tbl-speed}\nafter";
        let b = blocks(src);
        let t = table(&b[0]);
        assert_eq!(t.aligns, [Align::Left, Align::Right]);
        assert_eq!(text(&t.header[0].content), "Tool");
        assert!(matches!(&t.rows[0][0].content[0].kind, InlineKind::Code { code, .. } if code == "a|b"));
        assert_eq!((t.rows[1][0].merge, t.rows[1][1].merge), (Merge::Left, Merge::Up));
        assert_eq!(text(t.caption.as_ref().unwrap()), "Speeds");
        assert_eq!(t.label.as_deref(), Some("tbl-speed"));
        assert_eq!(&src[b[0].span.clone()], &src[..src.len() - 6]);
        assert!(matches!(b[1].kind, BlockKind::Paragraph(_)));
    }

    #[test]
    fn tables_are_strict() {
        assert_eq!(table(&blocks("| a | b |\n|:-:|---|")[0]).aligns, [Align::Center, Align::Left]);
        assert_eq!(kinds("a | b\n--- | ---"), ["p"]);
        assert_eq!(kinds("| a | b |\n|---|"), ["p"]);
        assert_eq!(kinds("| a |\n|:--|"), ["p"]);
        // A row of another width ends the table.
        assert_eq!(kinds("| a | b |\n|---|---|\n| 1 |"), ["table", "p"]);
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
        let src = "Rin\n: A language\n: Short\n    more\n\nrinc\n: Its compiler\n\n    Second.\n\nAfter";
        let b = blocks(src);
        assert_eq!(
            def_items(&b[0]),
            [
                ("Rin".to_owned(), vec!["A language".to_owned(), "Short more".to_owned()]),
                ("rinc".to_owned(), vec!["Its compiler|Second.".to_owned()]),
            ]
        );
        let BlockKind::DefList(items) = &b[0].kind else { panic!() };
        assert_eq!(&src[items[0].defs[0].marker.clone()], ": ");
        assert!(matches!(b[1].kind, BlockKind::Paragraph(_)));
        // The definition must be right under its term.
        assert_eq!(kinds("Term\n\n: def"), ["p", "p"]);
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
    fn containers_are_strict() {
        let b = blocks("text\n::: tip\nopen");
        assert!(
            matches!(&b[1].kind, BlockKind::Container { kind: ContainerKind::Tip, blocks, .. } if blocks.len() == 1)
        );
        assert_eq!(b[1].span.end, 17);
        // What isn't a container stays text, and says why.
        assert_eq!(kinds("::: nope\nx\n:::"), ["p", "p"]);
        assert_eq!(kinds("::: Note\nx"), ["p"]);
        assert_eq!(kinds(":::note\nx"), ["p"]);
        assert_eq!(kinds("::: notes\nx"), ["p"]);
        let errors = |src: &str| -> Vec<String> {
            parse(src).1.into_iter().map(|d| format!("{}: {}", &src[d.span.clone()], d)).collect()
        };
        assert_eq!(
            errors("::: nope\nx\n:::"),
            [
                format!(
                    "::: nope: there is no `::: nope` block; the blocks are {}",
                    ContainerKind::ALL.map(|k| k.name()).join(", ")
                ),
                ":::: this `:::` closes nothing; remove it, or open a block above with `::: kind`".to_owned(),
            ]
        );
        assert_eq!(errors("::: Note\nx"), ["::: Note: there is no `::: Note` block; write `::: note`"]);
        assert_eq!(
            errors("::: tip\nopen"),
            ["::: tip: this `::: tip` isn't closed; end it with `:::` on a line of its own"]
        );
    }

    #[test]
    fn unclosed_code_and_math_are_errors() {
        let errors = |src: &str| -> Vec<String> {
            parse(src).1.into_iter().map(|d| format!("{}: {}", &src[d.span.clone()], d.message)).collect()
        };
        assert_eq!(errors("````rust\nfn x\n```"), ["````rust: this code block isn't closed"]);
        assert_eq!(errors("```\nx\n```"), Vec::<String>::new());
        assert_eq!(errors("$$\nx^2"), ["$$: this formula isn't closed"]);
        assert_eq!(errors("$$\nx\n$$ junk"), ["$$ junk: after the closing `$$`, only a label may follow"]);
    }

    #[test]
    fn rows_must_fit_their_table() {
        let errors = |src: &str| -> Vec<String> {
            parse(src).1.into_iter().map(|d| format!("{}: {}", &src[d.span.clone()], d.message)).collect()
        };
        assert_eq!(errors("| a | b |\n|---|---|\n| 1 |"), ["| 1 |: this row has 1 cells; the table has 2"]);
        assert_eq!(errors("| a | b |\n|---|---|\n| 1 | 2"), ["| 1 | 2: a table row starts and ends with `|`"]);
        assert_eq!(errors("| a | b |\n|---|\n| 1 | 2 |"), ["|---|: this row has 1 cells; the header has 2"]);
        assert_eq!(errors("| a | b |\n|---|---|\n| 1 | 2 |\n\n| x |"), Vec::<String>::new());
    }

    #[test]
    fn footnote_definitions() {
        let src = "See[^a].\n\n[^a]: First\n    more\n\n    Second.\nafter";
        let b = blocks(src);
        let BlockKind::FootnoteDef { id, blocks: inner } = &b[1].kind else { panic!() };
        assert_eq!((id.as_str(), inner.len()), ("a", 2));
        assert_eq!(&src[b[1].span.clone()], "[^a]: First\n    more\n\n    Second.");
        assert_eq!(b.len(), 3);
        assert_eq!(kinds("[^a]:x"), ["p"]);
    }

    #[test]
    fn blocks_start_at_the_margin() {
        assert_eq!(kinds(" - a\n\n > q\n\n ---\n\n ::: note\n x"), ["p", "p", "p", "p"]);
        assert_eq!(kinds("\t# tab"), ["p"]);
    }

    /// How many blocks deep `blocks` nest, and the text of the innermost
    /// paragraph.
    fn depth(blocks: &[Block]) -> (usize, String) {
        let inner = |bs: &[Block]| {
            let (d, t) = depth(bs);
            (d + 1, t)
        };
        let mut deepest = (0, String::new());
        for b in blocks {
            let here = match &b.kind {
                BlockKind::Quote(bs)
                | BlockKind::Container { blocks: bs, .. }
                | BlockKind::FootnoteDef { blocks: bs, .. } => inner(bs),
                BlockKind::List(l) => inner(&l.items[0].blocks),
                BlockKind::Paragraph(i) => (0, text(i)),
                _ => (0, String::new()),
            };
            if here.0 >= deepest.0 {
                deepest = here;
            }
        }
        deepest
    }

    #[test]
    fn blocks_nest_at_most_max_nesting_deep() {
        let too_deep = format!("blocks nest at most {MAX_NESTING} deep");
        type Nested = fn(usize) -> String;
        let nested: [(&str, Nested); 3] = [
            ("quotes", |n| format!("{}x", "> ".repeat(n))),
            ("containers", |n| format!("{}x\n{}", "::: note\n".repeat(n), ":::\n".repeat(n))),
            ("lists", |n| (0..n).map(|k| format!("{}- x\n", "  ".repeat(k))).collect()),
        ];
        for (what, src) in nested {
            for n in [MAX_NESTING - 1, MAX_NESTING] {
                let src = src(n);
                assert_eq!(depth(&blocks(&src)).0, n, "{what} {n}");
                assert_eq!(errors(&src), [], "{what} {n}");
            }
            let src = src(MAX_NESTING + 1);
            let (doc, diagnostics) = parse(&src);
            assert_eq!(depth(&doc.blocks).0, MAX_NESTING, "{what}");
            assert_eq!(diagnostics.len(), 1, "{what}: {:?}", diagnostics);
            assert_eq!(diagnostics[0].message, too_deep, "{what}");
        }
        // What is too deep is read as text, markers and all.
        let src = format!("{}x", "> ".repeat(MAX_NESTING + 1));
        assert_eq!(depth(&blocks(&src)), (MAX_NESTING, "> x".to_owned()));
        assert_eq!(errors(&src), [("> x", too_deep.clone())]);
        let src = format!("{}x\n{}", "::: note\n".repeat(MAX_NESTING + 1), ":::\n".repeat(MAX_NESTING + 1));
        assert_eq!(depth(&blocks(&src)), (MAX_NESTING, "::: note x :::".to_owned()));
    }

    #[test]
    fn kinds_of_blocks_nest_in_each_other_as_deep_as_one_kind() {
        let markers = ["> ", "- ", "1. ", "[^n]: "];
        let mixed = |n: usize| (0..n).map(|k| markers[k % markers.len()]).collect::<String>() + "x";
        for n in [MAX_NESTING - 1, MAX_NESTING] {
            assert_eq!(depth(&blocks(&mixed(n))).0, n);
            assert_eq!(errors(&mixed(n)), []);
        }
        let (doc, diagnostics) = parse(&mixed(MAX_NESTING + 1));
        assert_eq!(depth(&doc.blocks).0, MAX_NESTING);
        assert_eq!(diagnostics.len(), 1);
    }

    #[test]
    fn blocks_nested_thousands_deep_are_an_error_not_a_crash() {
        for src in [
            format!("{}x", "> ".repeat(10_000)),
            format!("{}x", ["> ", "- ", "1. ", "[^n]: "].repeat(2_500).concat()),
            format!("{}x\n{}", "::: note\n".repeat(10_000), ":::\n".repeat(10_000)),
        ] {
            let (doc, diagnostics) = parse(&src);
            assert_eq!(depth(&doc.blocks).0, MAX_NESTING);
            assert_eq!(diagnostics.len(), 1, "{:?}", &diagnostics[..1]);
        }
    }
}
