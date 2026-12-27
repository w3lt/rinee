//! Block parsing.
//!
//! The parser reads the document's lines forward, once. A block starts at
//! the start of a line; a line starting with a space only continues a
//! paragraph. Blocks that are scopes (front matter, `@source(…)`,
//! `@img(…)` and command blocks, code, math and callouts among them) find
//! their own end: each reads its lines to its closer. A line closing a
//! callout around it ends it unclosed, met before its closer, as does the
//! end of the document; in code such a line is code. Each decides at the
//! line it comes to: none looks for a closer ahead.
//! Every other block (lists, quotes, footnotes, definitions, tables) is
//! structure: lines of text.
//!
//! # Command blocks
//!
//! A command block is `@name(arguments) {#label}`, its body, and
//! `@end(name)`, for each command the command table places as a block
//! ([`Place::Block`]). One mechanism, [`Parser::delimited`], reads every
//! one: the opener, its arguments and the label after them, the closer,
//! the two scopes (the arguments, [`ScopeKind::BlockArguments`], and the
//! body, of the block's own kind), and what is unclosed. The block's type
//! reads the rest: its body, a [`Body`] it is handed, and what its
//! arguments and body mean.
//!
//! A body is read line by line by its type's grammar ([`Body`]), or, for a
//! callout, as blocks ([`Contents`]), first its structural command,
//! `@title(…)`, which only its body holds.
//!
//! Only a line at the margin starting `@end(name)`, the block's own name,
//! closes it. It does so past what is left open in the block: a series'
//! arguments, or the block's own.
//!
//! Spans point into the source, as every line keeps its offset there.

use crate::ast::*;
use crate::commands::{Place, Syntax, body_command, line_command};
use crate::inline::{self, Opts};
use crate::scope::{Out, Scope, ScopeKind};
use crate::{Diagnostic, MAX_NESTING};

/// The tree of `src`, its scopes (unlinked, the root among them) and what
/// parsing it found wrong. The tree is still the best reading of the
/// source.
pub(crate) fn parse(src: &str) -> (Document, Vec<Scope>, Vec<Diagnostic>) {
    let mut start = 0;
    let lines = src
        .split('\n')
        .map(|text| {
            let line = Line { start, text };
            start += text.len() + 1;
            line
        })
        .collect();
    let mut out = Out::default();
    out.scope(ScopeKind::Root, 0..0, 0..src.len(), None);
    let mut p = Parser { src, lines, out, depth: 0, within: None };
    let (front_matter, first) = p.front_matter();
    let (Contents { blocks, .. }, _) = p.blocks(first);
    let mut out = p.out;
    out.diagnostics.extend(misplaced_sources(&blocks));
    out.labels.sort_by_key(|l| l.span.start);
    // The first word on a span stands: an image's path that isn't one is
    // also no `key=value`.
    out.diagnostics.sort_by_key(|d| (d.span.start, d.span.end));
    out.diagnostics.dedup_by(|later, first| later.span == first.span);
    (Document { front_matter, blocks, labels: out.labels }, out.scopes, out.diagnostics)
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
    /// The line, without its `\n`.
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

struct Parser<'a> {
    src: &'a str,
    lines: Vec<Line<'a>>,
    out: Out,
    /// How many callouts hold the lines being read.
    depth: usize,
    /// The command block whose blocks are being read, if any: its closer
    /// ends them, and its structural commands are its.
    within: Option<&'static str>,
}

impl<'a> Parser<'a> {
    fn report(&mut self, d: Diagnostic) {
        self.out.report(d);
    }

    /// The content of a scope whose delimiters are lines, opened by line
    /// `open` and read to line `stop`, its closer if it is `closed`: the
    /// lines between. Without one, it is empty where the closer starts, or,
    /// nothing closing it, at the end of its opener's line, as what holds it
    /// may end there.
    fn between(&self, open: usize, stop: usize, closed: bool) -> Span {
        let start = self.lines.get(open + 1).map_or(self.src.len(), |l| l.start);
        let end = self.end_before(stop);
        if closed { start..end.max(start) } else { start.min(end)..end }
    }

    /// Where the lines before line `j` end: at the end of the text when it
    /// is past the last.
    fn end_before(&self, j: usize) -> usize {
        if j < self.lines.len() { self.lines[j - 1].end() } else { self.src.len() }
    }

    /// The line after the one `at` is on, or ends.
    fn line_after(&self, at: usize) -> usize {
        self.lines.partition_point(|l| l.start <= at)
    }

    /// The blocks open here that an `@end(name)` line may close, past what
    /// is left open in them: the one being read, and block `own`.
    fn open_blocks(&self, own: Option<&'static str>) -> Vec<&'static str> {
        self.within.into_iter().chain(own).collect()
    }

    /// The text of `span`, one line's, as [`inline::line`] reads it.
    fn line(&mut self, span: Span, opts: Opts) -> inline::Read {
        inline::line(self.src, span, opts, &mut self.out)
    }

    /// The text of `span` without a label, maybe empty.
    fn text(&mut self, span: Span) -> Vec<Inline> {
        self.line(span, Opts::default()).inlines
    }

    /// The text of `span` and the label that may end it.
    fn labelled(&mut self, span: Span) -> (Vec<Inline>, Option<String>) {
        let read = self.line(span, Opts { label: true, breaks: false });
        (read.inlines, read.label.map(|l| l.0))
    }

    /// `---`, `key: value` lines and `---` opening the document: the front
    /// matter, and the line after it. A value is taken as written; blank
    /// lines are allowed. Without its closing `---`, the first is a rule.
    fn front_matter(&mut self) -> (Option<FrontMatter>, usize) {
        if self.lines[0].marker() != "---" {
            return (None, 0);
        }
        let Some(close) = self.lines.iter().skip(1).position(|l| l.marker() == "---").map(|c| c + 1) else {
            return (None, 0);
        };
        let content = self.between(0, close, true);
        let closer = self.lines[close].start;
        self.out.scope(ScopeKind::FrontMatter, 0..3, content, Some(closer..closer + 3));
        let mut entries: Vec<Entry> = Vec::new();
        let mut keys = std::collections::HashSet::new();
        for k in 1..close {
            let l = self.lines[k];
            if l.is_blank() {
                continue;
            }
            let line = l.start..l.start + l.marker().len();
            let Some((key, value)) = l.marker().split_once(':') else {
                self.report(Diagnostic::error(line, "a front matter line is `key: value`"));
                continue;
            };
            let key_span = l.start..l.start + key.len();
            if key.is_empty() || !key.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-') {
                let d = Diagnostic::error(key_span, "a front matter key is lower-case letters, digits and `-`");
                self.report(d.help("write `key: value`, the key at the start of the line"));
                continue;
            }
            let value = match value.strip_prefix(' ') {
                Some(v) if !v.starts_with(char::is_whitespace) => v,
                _ if value.is_empty() => value,
                _ => {
                    let d = Diagnostic::error(line, format!("`{key}:` is followed by one space, then the value"));
                    self.report(d.help(format!("write `{key}: {}`", value.trim())));
                    continue;
                }
            };
            if !keys.insert(key) {
                let d = Diagnostic::error(key_span, format!("`{key}` is set already"));
                self.report(d.help("set each key once"));
                continue;
            }
            let start = l.start + l.marker().len() - value.len();
            entries.push(Entry {
                key: key.to_owned(),
                value: value.to_owned(),
                value_span: start..start + value.len(),
            });
        }
        (Some(FrontMatter { span: 0..self.lines[close].end(), entries }), close + 1)
    }

    /// The blocks from line `i`: to the end, or, in a command block holding
    /// blocks ([`Parser::within`]), to the line closing it. There its
    /// `@title(…)` comes first, before the blocks; one anywhere else is an
    /// error, and its line is left out. Returns what they hold and where
    /// they stop.
    fn blocks(&mut self, mut i: usize) -> (Contents, Stop) {
        let mut read = Contents::default();
        while i < self.lines.len() {
            let line = self.lines[i];
            if line.is_blank() {
                i += 1;
                continue;
            }
            if let Some(name) = self.within {
                if let Some(close) = closer(self.src, line.start..line.end(), name, &mut self.out) {
                    return (read, Stop { line: i, close: Some(close) });
                }
                if body_command(line.text, name).is_some_and(|c| c.name == "title") {
                    if read.title.is_none() && read.blocks.is_empty() {
                        read.title = self.title(line);
                    } else {
                        self.report(misplaced_title(line, name, read.title.is_some()));
                    }
                    i += 1;
                    continue;
                }
            }
            if line_command(line.text).is_some_and(|c| c.name == "end") {
                // A closer outside any command block: no block.
                self.report(stray_end(line));
                i += 1;
                continue;
            }
            let (block, next) = self.block(i);
            read.blocks.push(block);
            i = next.max(i + 1);
        }
        (read, Stop { line: self.lines.len(), close: None })
    }

    /// The blocks of the command block `name`, from line `first` to the
    /// line closing it: what they hold, and where they stop.
    fn holding_blocks(&mut self, first: usize, name: &'static str) -> (Contents, Stop) {
        let around = self.within.replace(name);
        self.depth += 1;
        let read = self.blocks(first);
        self.depth -= 1;
        self.within = around;
        read
    }

    /// `@title(text)` on `line`: its text, read as any text is, to the `)`
    /// closing it on its line, nothing after it. One left open is none.
    fn title(&mut self, line: Line<'a>) -> Option<Title> {
        let open = line.start + "@title".len();
        let opening = line.start..open + 1;
        let mark = self.out.mark();
        let text = inline::title(self.src, open, line.end(), &mut self.out);
        let Some(close) = text.close else {
            self.out.forget_diagnostics(mark);
            self.out.scope(ScopeKind::Title, opening.clone(), open + 1..line.end(), None);
            let d = Diagnostic::error(opening, "`@title(` isn't closed on its line");
            self.report(d.help(inline::closing_help(text.has_parens)));
            return None;
        };
        self.out.scope(ScopeKind::Title, opening, open + 1..close, Some(close..close + 1));
        let rest = &self.src[close + 1..line.end()];
        let after = rest.trim();
        if !after.is_empty() {
            let at = close + 1 + rest.len() - rest.trim_start().len();
            let d = Diagnostic::error(at..at + after.len(), "nothing may follow `@title(…)` on its line");
            self.report(d.help("put what follows on a line of its own"));
        }
        let span = line.start..close + 1;
        // Only blank text: a footnote's or a citation's mark is no text,
        // yet shows.
        if text.inlines.iter().all(|i| matches!(&i.kind, InlineKind::Text(t) if t.trim().is_empty())) {
            let d = Diagnostic::error(span.clone(), "a title holds text");
            self.report(d.help("leave `@title(…)` out for none"));
        }
        Some(Title { content: text.inlines, span })
    }

    /// The block starting at line `i`, and the line after it.
    fn block(&mut self, i: usize) -> (Block, usize) {
        let line = self.lines[i];
        if !line.at_margin() {
            let d = Diagnostic::error(
                line.start..line.trimmed_span().end,
                "a line starting with a space continues a paragraph",
            )
            .help("remove the spaces starting it: blocks don't nest");
            self.report(d);
            return self.paragraph(i);
        }
        let one_line = |b: Block| (b, i + 1);
        if let Some(b) = self.source(i) {
            return b;
        }
        if let Some(b) = self.figure(i) {
            return b;
        }
        if let Some(b) = self.command_block(i) {
            return b;
        }
        if let Some(b) = self.heading(line) {
            return one_line(b);
        }
        if let Some(b) = thematic_break(line).or_else(|| page_break(line)) {
            return one_line(b);
        }
        if let Some(b) = self.references(line) {
            return one_line(b);
        }
        if let Some(b) = self.quote(i) {
            return b;
        }
        if let Some(b) = self.list(i) {
            return b;
        }
        if let Some(b) = self.footnote_def(line) {
            return one_line(b);
        }
        if let Some(b) = self.table(i) {
            return b;
        }
        if let Some(b) = self.def_list(i) {
            return b;
        }
        self.paragraph(i)
    }

    /// A callout nested too deep, from line `i` to the `@end(callout)`
    /// closing it: an error, and its lines read as a paragraph's, commands
    /// and all, which are no errors of their own. The callouts in it count
    /// only to find that closer.
    fn too_deep(&mut self, i: usize) -> (Block, usize) {
        let line = self.lines[i];
        let d = Diagnostic::error(line.trimmed_span(), format!("callouts nest at most {MAX_NESTING} deep"))
            .help("what nests deeper is read as text");
        self.report(d);
        let mut depth = 0usize;
        let close = (i + 1..self.lines.len()).find(|&j| {
            let l = self.lines[j];
            if line_command(l.text).is_some_and(|c| c.name == "callout") {
                depth += 1;
            } else if l.text.starts_with("@end(callout)") {
                if depth == 0 {
                    return true;
                }
                depth -= 1;
            }
            false
        });
        let last = close.unwrap_or(self.lines.len() - 1);
        let lines: Vec<(Span, usize)> = self.lines[i..=last].iter().map(|l| (l.trimmed_span(), l.end())).collect();
        let mark = self.out.mark();
        let inlines = inline::lines(self.src, &lines, &mut self.out);
        self.out.forget_diagnostics(mark);
        (Block { kind: BlockKind::Paragraph(inlines), span: line.start..self.lines[last].end() }, last + 1)
    }

    /// `@img("path", key=value, …) {#label}` from line `i` to the `)`
    /// closing it, or a line closing the block around it, or the end of the
    /// document: its arguments may take lines, blank ones too. An unclosed
    /// one is still a figure of its path, numbered while it is written; what
    /// follows isn't checked.
    fn figure(&mut self, i: usize) -> Option<(Block, usize)> {
        let line = self.lines[i];
        line_command(line.text).filter(|c| c.syntax == Syntax::Figure)?;
        let open = line.start + "@img".len();
        let opening = line.start..open + 1;
        let mark = self.out.mark();
        let parsed = crate::args::read_in(self.src, open, &self.open_blocks(None), &mut self.out);
        let args = parsed.groups.into_iter().flatten().chain(parsed.unclosed);
        let Some(end) = parsed.end else {
            // What it holds isn't checked.
            self.out.forget_diagnostics(mark);
            self.out.scope(ScopeKind::Figure, opening.clone(), open + 1..parsed.stop, None);
            let d = Diagnostic::error(opening.clone(), "`@img(` isn't closed");
            let d = d.help(inline::closing_help(parsed.has_parens));
            self.report(d);
            let path = args.take(1).filter(|a| a.key.is_none());
            let figure = crate::figures::figure(path.collect(), &opening, None, &mut Vec::new());
            let block = Block { kind: BlockKind::Figure(figure), span: line.start..parsed.stop };
            return Some((block, self.line_after(parsed.stop)));
        };
        self.out.scope(ScopeKind::Figure, opening.clone(), open + 1..end - 1, Some(end - 1..end));
        let (label, block_end, last) = self.label_after(end, "img");
        let mut diagnostics = Vec::new();
        let figure = crate::figures::figure(args.collect(), &opening, label, &mut diagnostics);
        diagnostics.into_iter().for_each(|d| self.report(d));
        Some((Block { kind: BlockKind::Figure(figure), span: line.start..block_end }, last + 1))
    }

    /// The label that may follow the `)` ending at `end` of an `@name(…)`
    /// on its line, where nothing else may: the label, where the block
    /// ends, and the line it ends on.
    fn label_after(&mut self, end: usize, name: &str) -> (Option<String>, usize, usize) {
        let last = self.lines.partition_point(|l| l.start < end) - 1;
        let after_end = (self.lines[last].start + self.lines[last].marker().len()).max(end);
        match lone_label(self.src, end, after_end) {
            Some(Some((label, span))) => {
                self.out.labels.push(Label { name: label.clone(), span: span.clone() });
                (Some(label), span.end, last)
            }
            Some(None) => (None, end, last),
            None => {
                let after = &self.src[end..after_end];
                let at = after_end - after.trim_start().len()..after_end;
                let d = Diagnostic::error(at, format!("after an `@{name}(…)`, only a label may follow"));
                self.report(d.help(format!("write `@{name}(…)`, or `@{name}(…) {{#label}}`")));
                (None, end, last)
            }
        }
    }

    /// The line the `)` ending at `end` of an `@name(…)` is on, where
    /// nothing may follow it.
    fn alone_after(&mut self, end: usize, name: &str) -> usize {
        let last = self.lines.partition_point(|l| l.start < end) - 1;
        let after = &self.src[end..self.lines[last].end()];
        let rest = after.trim();
        if !rest.is_empty() {
            let at = end + (after.len() - after.trim_start().len());
            let d = Diagnostic::error(at..at + rest.len(), format!("nothing may follow a `@{name}(…)` on its line"));
            self.report(d);
        }
        last
    }

    /// The command block from line `i`, by its type: one the command table
    /// places as a block.
    fn command_block(&mut self, i: usize) -> Option<(Block, usize)> {
        let command = line_command(self.lines[i].text).filter(|c| c.place == Place::Block)?;
        let src = self.src;
        Some(match command.name {
            "math" => self.delimited(
                i,
                "math",
                ScopeKind::MathBlock,
                true,
                |p, first, _| p.by_lines(first, "math", p.within, crate::math::block_body),
                |opener, read, _, out| crate::math::block(src, opener, read, out),
            ),
            "chart" => self.delimited(
                i,
                "chart",
                ScopeKind::Chart,
                true,
                |p, first, _| p.by_lines(first, "chart", p.within, crate::charts::body),
                |opener, series, closed, out| BlockKind::Chart(crate::charts::chart(opener, series, closed, out)),
            ),
            "plot" => self.delimited(
                i,
                "plot",
                ScopeKind::Plot,
                true,
                |p, first, _| p.by_lines(first, "plot", p.within, crate::plots::body),
                |opener, functions, closed, out| {
                    BlockKind::Plot(Box::new(crate::plots::plot(opener, functions, closed, out)))
                },
            ),
            "code" => self.delimited(
                i,
                "code",
                ScopeKind::CodeBlock,
                false,
                // Its lines are code, whatever they close, once it is open.
                |p, first, open| p.by_lines(first, "code", p.within.filter(|_| !open), |b| b.rest()),
                |opener, code, _, out| crate::code::block(src, opener, code, out),
            ),
            "callout" if self.depth >= MAX_NESTING => self.too_deep(i),
            "callout" => self.delimited(
                i,
                "callout",
                ScopeKind::Container,
                true,
                |p, first, _| p.holding_blocks(first, "callout"),
                |opener, contents, _, out| crate::callouts::callout(opener, contents, out),
            ),
            name => unreachable!("the command block `@{name}` has no type"),
        })
    }

    /// The command block `name` from line `i`, in a scope of `kind`:
    /// `@name(arguments)` (the arguments may take lines), then ` {#label}`
    /// if it is `labelled`, else nothing, on that line; the body's lines,
    /// as `body` reads them from the first, to the line starting
    /// `@end(name)` that it finds, or to where it stops without one: a line
    /// closing the block around it, or the end of the document. It is told
    /// whether the arguments are closed. `block`
    /// makes the block of them: of its opener, what its body read, and
    /// whether it is closed, its diagnostics going to the `Vec` it is given.
    ///
    /// Arguments that aren't closed run to such a line too: only the first
    /// is kept, unchecked (what `block` finds wrong goes), and no body is
    /// left to read. A body that isn't closed is read but not checked: its
    /// diagnostics go.
    fn delimited<T>(
        &mut self,
        i: usize,
        name: &'static str,
        kind: ScopeKind,
        labelled: bool,
        body: impl FnOnce(&mut Self, usize, bool) -> (T, Stop),
        block: impl FnOnce(Opener, T, bool, &mut Vec<Diagnostic>) -> BlockKind,
    ) -> (Block, usize) {
        let line = self.lines[i];
        let open = line.start + 1 + name.len();
        let opening = line.start..open + 1;
        let mark = self.out.mark();
        let parsed = crate::args::read_in(self.src, open, &self.open_blocks(Some(name)), &mut self.out);
        let args = parsed.groups.into_iter().flatten();
        let (args, label, last) = match parsed.end {
            Some(end) => {
                self.out.scope(ScopeKind::BlockArguments, open..open + 1, open + 1..end - 1, Some(end - 1..end));
                let (label, last) = if labelled {
                    let (label, _, last) = self.label_after(end, name);
                    (label, last)
                } else {
                    (None, self.alone_after(end, name))
                };
                (args.collect(), label, last)
            }
            None => {
                self.out.forget_diagnostics(mark);
                self.out.scope(ScopeKind::BlockArguments, open..open + 1, open + 1..parsed.stop, None);
                let d = Diagnostic::error(opening.clone(), format!("`@{name}(` isn't closed"));
                self.report(d.help(inline::closing_help(parsed.has_parens)));
                // Its path only, as an image's: what follows it isn't checked,
                // nor referred to.
                let first = args.chain(parsed.unclosed).take(1).filter(|a| a.key.is_none());
                (first.collect(), None, self.line_after(parsed.stop) - 1)
            }
        };
        let mark = self.out.mark();
        let (content, stop) = body(self, last + 1, parsed.end.is_some());
        let closed = stop.close.is_some();
        if parsed.end.is_some() || closed {
            self.out.scope(kind, line.start..open, self.between(last, stop.line, closed), stop.close.clone());
        }
        if parsed.end.is_none() || !closed {
            self.out.forget_diagnostics(mark);
        }
        if parsed.end.is_some() && !closed {
            let d = Diagnostic::error(line.start..open, format!("`@{name}(…)` isn't closed"))
                .help(format!("end it with `@end({name})` on a line of its own"));
            self.report(d);
        }
        let mut diagnostics = Vec::new();
        let kind = block(Opener { opening, args, label }, content, closed, &mut diagnostics);
        if parsed.end.is_some() {
            diagnostics.into_iter().for_each(|d| self.report(d));
        }
        let end = stop.close.map_or_else(|| self.end_before(stop.line), |c| c.end);
        (Block { kind, span: line.start..end }, stop.line + usize::from(closed))
    }

    /// The body of the command block `name` from line `first`, read line by
    /// line by `read`, its grammar, to its closer or that of `around`: what
    /// it read, and where it stopped.
    fn by_lines<T>(
        &mut self,
        first: usize,
        name: &'static str,
        around: Option<&'static str>,
        read: impl FnOnce(&mut Body) -> T,
    ) -> (T, Stop) {
        let next = self.lines.get(first).map_or(self.src.len() + 1, |l| l.start);
        let mut body = Body { src: self.src, name, around, next, out: &mut self.out, close: None };
        let content = read(&mut body);
        let stop = Stop { line: self.lines.partition_point(|l| l.start < body.next), close: body.close };
        (content, stop)
    }

    /// `@source(id, key=value, …)` from line `i` to the `)` closing it, or
    /// where an unclosed figure ends: its arguments may take lines, blank
    /// ones too.
    fn source(&mut self, i: usize) -> Option<(Block, usize)> {
        let line = self.lines[i];
        line_command(line.text).filter(|c| c.syntax == Syntax::Declaration)?;
        let open = line.start + "@source".len();
        let opening = line.start..open + 1;
        let mark = self.out.mark();
        let parsed = crate::args::read_in(self.src, open, &self.open_blocks(None), &mut self.out);
        let Some(end) = parsed.end else {
            // What it holds isn't checked.
            self.out.forget_diagnostics(mark);
            self.out.scope(ScopeKind::Source, opening.clone(), open + 1..parsed.stop, None);
            let d = Diagnostic::error(opening.clone(), "`@source(` isn't closed");
            let d = d.help(inline::closing_help(parsed.has_parens));
            self.report(d);
            let source = Source { id: String::new(), id_span: open + 1..open + 1, fields: Vec::new() };
            let block = Block { kind: BlockKind::Source(source), span: line.start..parsed.stop };
            return Some((block, self.line_after(parsed.stop)));
        };
        self.out.scope(ScopeKind::Source, opening.clone(), open + 1..end - 1, Some(end - 1..end));
        let last = self.alone_after(end, "source");
        let mut args = parsed.groups.into_iter().flatten();
        let (id, id_span) = match args.next() {
            Some(Arg { key: None, value: Value { kind: ValueKind::Name(id), span }, .. }) => (id, span),
            first => {
                let at = first.map_or(opening, |a| a.span);
                self.report(Diagnostic::error(at.clone(), "a source starts with its id: `@source(id, …)`"));
                (String::new(), at.start..at.start)
            }
        };
        let mut fields: Vec<Arg> = Vec::new();
        let mut set = std::collections::HashSet::new();
        for arg in args {
            let Some(key) = &arg.key else {
                self.report(Diagnostic::error(arg.span.clone(), "a source's field is `key=value`"));
                continue;
            };
            if !set.insert(key.clone()) {
                let d = Diagnostic::error(arg.span.clone(), format!("`{key}` is set twice"));
                self.report(d.help("set each field once"));
                continue;
            }
            fields.push(arg);
        }
        let source = Source { id, id_span, fields };
        Some((Block { kind: BlockKind::Source(source), span: line.start..end }, last + 1))
    }

    /// `@references()` alone on `line`.
    fn references(&mut self, line: Line<'a>) -> Option<Block> {
        line_command(line.text).filter(|c| c.syntax == Syntax::Nothing)?;
        let open = line.start..line.start + "@references(".len();
        let close = line.text.find(')').map(|c| line.start + c);
        let content = open.end..close.unwrap_or(line.end());
        self.out.scope(ScopeKind::References, open, content, close.map(|c| c..c + 1));
        if line.marker() != "@references()" {
            let d = Diagnostic::error(line.trimmed_span(), "`@references()` takes nothing, on a line of its own");
            self.report(d.help("write `@references()` where the list goes"));
        }
        Some(Block { kind: BlockKind::References, span: line.trimmed_span() })
    }

    /// `[^id]: text`, on one line.
    fn footnote_def(&mut self, line: Line<'a>) -> Option<Block> {
        let (id, text) = footnote_head(line)?;
        let blocks = self.one_paragraph(text);
        Some(Block { kind: BlockKind::FootnoteDef { id: id.to_owned(), blocks }, span: line.start..line.end() })
    }

    /// The text of `line`, a paragraph, if it has any.
    fn one_paragraph(&mut self, line: Line<'a>) -> Vec<Block> {
        let span = line.trimmed_span();
        if span.is_empty() {
            return Vec::new();
        }
        let inlines = self.text(span.clone());
        vec![Block { kind: BlockKind::Paragraph(inlines), span: span.start..line.end() }]
    }

    /// `#` to `######`, then a space and the title, maybe labelled
    /// `{#label}`; or the `#`s alone.
    fn heading(&mut self, line: Line<'a>) -> Option<Block> {
        let level = heading_level(line)?;
        let (content, label) = self.labelled(line.skip(level).trimmed_span());
        let kind = BlockKind::Heading { level: level as u8, content, label };
        Some(Block { kind, span: line.start..line.end() })
    }

    /// Lines up to a blank one or one starting a block.
    fn paragraph(&mut self, i: usize) -> (Block, usize) {
        let j = (i + 1..self.lines.len())
            .find(|&j| self.lines[j].is_blank() || interrupts(self.lines[j], self.within))
            .unwrap_or(self.lines.len());
        let lines: Vec<(Span, usize)> = self.lines[i..j].iter().map(|l| (l.trimmed_span(), l.end())).collect();
        let inlines = inline::lines(self.src, &lines, &mut self.out);
        (Block { kind: BlockKind::Paragraph(inlines), span: self.lines[i].start..self.lines[j - 1].end() }, j)
    }

    /// Lines starting `> `, read as a paragraph's lines. A lone `>` is an
    /// error, and adds no line.
    fn quote(&mut self, i: usize) -> Option<(Block, usize)> {
        quote_line(self.lines[i])?;
        let mut j = i;
        let mut text = Vec::new();
        while let Some(t) = self.lines.get(j).and_then(|&l| quote_line(l)) {
            let l = self.lines[j];
            match t {
                Some(t) => text.push((t.trimmed_span(), l.end())),
                None => {
                    let d = Diagnostic::error(l.start..l.start + 1, "a quote line is `> ` and text")
                        .help("remove the line: a quote is one paragraph");
                    self.report(d);
                }
            }
            j += 1;
        }
        let blocks = match (text.first(), text.last()) {
            (Some(first), Some(last)) => {
                let span = first.0.start..last.1;
                let inlines = inline::lines(self.src, &text, &mut self.out);
                vec![Block { kind: BlockKind::Paragraph(inlines), span }]
            }
            _ => Vec::new(),
        };
        Some((Block { kind: BlockKind::Quote(blocks), span: self.lines[i].start..self.lines[j - 1].end() }, j))
    }

    /// A header row, an alignment row, then rows as wide; `: Caption
    /// {#label}` may follow. Rows start and end with `|`.
    fn table(&mut self, i: usize) -> Option<(Block, usize)> {
        let aligns = self.lines.get(i + 1).and_then(|&l| alignments(l))?;
        if !self.lines[i].text.starts_with('|') {
            return None;
        }
        let mark = self.out.mark();
        let Some(header) = self.row(i) else {
            self.out.rollback(mark);
            return None;
        };
        if header.len() != aligns.len() {
            self.out.rollback(mark);
            let row = self.lines[i + 1];
            self.report(Diagnostic::error(
                row.start..row.start + row.marker().len(),
                format!("this row has {} cells; the header has {}", aligns.len(), header.len()),
            ));
            return None;
        }
        let mut rows = Vec::new();
        let mut j = i + 2;
        while let Some(&l) = self.lines.get(j).filter(|l| l.text.starts_with('|')) {
            let mark = self.out.mark();
            // A row that isn't one of the table's ends it, but meant to be one.
            let what = match self.row(j) {
                Some(cells) if cells.len() == aligns.len() => {
                    rows.push(cells);
                    j += 1;
                    continue;
                }
                Some(cells) => format!("this row has {} cells; the table has {}", cells.len(), aligns.len()),
                None => "a table row starts and ends with `|`, and its last `|` closes its last cell".to_owned(),
            };
            self.out.rollback(mark);
            self.report(Diagnostic::error(l.start..l.start + l.marker().len(), what));
            break;
        }
        let mut end = self.lines[j - 1].end();
        let (mut caption, mut label) = (None, None);
        if let Some(&l) = self.lines.get(j).filter(|l| l.text.starts_with(": ")) {
            let (c, lab) = self.labelled(l.skip(2).trimmed_span());
            caption = Some(c);
            label = lab;
            end = l.end();
            j += 1;
        }
        let table = Table { aligns, header, rows, caption, label };
        Some((Block { kind: BlockKind::Table(table), span: self.lines[i].start..end }, j))
    }

    /// The cells of the row on line `i`, if it is one.
    fn row(&mut self, i: usize) -> Option<Vec<Cell>> {
        let line = self.lines[i];
        let span = line.start..line.start + line.marker().len();
        let cells = inline::row(self.src, span, &mut self.out)?;
        Some(
            cells
                .into_iter()
                .map(|(span, content)| {
                    let merge = match &self.src[span.clone()] {
                        "<" => Merge::Left,
                        "^" => Merge::Up,
                        _ => Merge::None,
                    };
                    let content = if merge == Merge::None { content } else { Vec::new() };
                    Cell { span, content, merge }
                })
                .collect(),
        )
    }

    /// Whether line `i` is a term: a line of text with a definition right
    /// under it.
    fn is_term(&self, i: usize) -> bool {
        let line = self.lines[i];
        !line.is_blank()
            && line.at_margin()
            && def_marker(line).is_none()
            && !interrupts(line, self.within)
            && self.lines.get(i + 1).is_some_and(|&l| def_marker(l).is_some())
    }

    /// Terms, each followed by one or more `: ` definitions, each on a line.
    fn def_list(&mut self, i: usize) -> Option<(Block, usize)> {
        if !self.is_term(i) {
            return None;
        }
        let mut items = Vec::new();
        let mut j = i;
        loop {
            let line = self.lines[j];
            let inlines = self.text(line.trimmed_span());
            let term = Block { kind: BlockKind::Paragraph(inlines), span: line.start..line.end() };
            let mut defs = Vec::new();
            j += 1;
            while let Some(&l) = self.lines.get(j).filter(|&&l| def_marker(l).is_some()) {
                let blocks = self.one_paragraph(l.skip(2));
                defs.push(Definition { span: l.start..l.end(), marker: l.start..l.start + 2, blocks });
                j += 1;
            }
            items.push(DefItem { term, defs });
            match (j..self.lines.len()).find(|&k| !self.lines[k].is_blank()) {
                Some(next) if self.is_term(next) => j = next,
                _ => break,
            }
        }
        let end = items.last().and_then(|it| it.defs.last()).map_or(self.lines[i].end(), |d| d.span.end);
        Some((Block { kind: BlockKind::DefList(items), span: self.lines[i].start..end }, j))
    }

    /// Items of one kind, bullets or numbers, each on a line, blank lines
    /// between them allowed.
    fn list(&mut self, i: usize) -> Option<(Block, usize)> {
        let first = list_marker(self.lines[i])?;
        let mut items = Vec::new();
        let mut j = i;
        let mut tight = true;
        while let Some(m) = self.lines.get(j).and_then(|&l| list_marker(l)).filter(|m| m.ordered == first.ordered) {
            items.push(self.list_item(self.lines[j], &m));
            j += 1;
            let k = (j..self.lines.len()).find(|&k| !self.lines[k].is_blank()).unwrap_or(self.lines.len());
            if k > j && self.lines.get(k).and_then(|&l| list_marker(l)).is_some_and(|n| n.ordered == first.ordered) {
                tight = false;
                j = k;
            }
        }
        let span = self.lines[i].start..items.last().map_or(self.lines[i].end(), |it: &ListItem| it.span.end);
        let list = List { ordered: first.ordered, start: first.number, tight, items };
        Some((Block { kind: BlockKind::List(list), span }, j))
    }

    /// The item on `line`, its marker `m`.
    fn list_item(&mut self, line: Line<'a>, m: &Marker) -> ListItem {
        let mut text = line.skip(m.width);
        let mut marker = line.start..line.start + m.len;
        let mut task = None;
        for (pat, done) in [("[ ]", false), ("[x]", true)] {
            if text.text.strip_prefix(pat).is_some_and(|r| r.is_empty() || r.starts_with(' ')) {
                task = Some(done);
                marker.end = text.start + 3;
                text = text.skip((pat.len() + 1).min(text.text.len()));
                break;
            }
        }
        let blocks = self.one_paragraph(text);
        ListItem { span: line.start..line.end().max(marker.end), marker, task, blocks }
    }
}

/// Whether `line` starts a block that ends a paragraph: any block that
/// starts on one line, or, in the command block `within`, a structural
/// command of its.
fn interrupts(line: Line, within: Option<&str>) -> bool {
    line.at_margin()
        && (line_command(line.text).is_some()
            || within.is_some_and(|name| body_command(line.text, name).is_some())
            || heading_level(line).is_some()
            || line.marker() == "---"
            || line.marker() == "\\newpage"
            || quote_line(line).is_some()
            || list_marker(line).is_some()
            || footnote_head(line).is_some())
}

/// How many `#`s open a heading on `line`: one to six, then a space or
/// nothing.
fn heading_level(line: Line) -> Option<usize> {
    let level = line.text.bytes().take_while(|&c| c == b'#').count();
    let rest = &line.text[level..];
    ((1..=6).contains(&level) && (rest.trim_end().is_empty() || rest.starts_with(' '))).then_some(level)
}

/// What a quote line holds: `Some(text)` after `> `, `Some(None)` for a
/// lone `>`.
fn quote_line(line: Line) -> Option<Option<Line>> {
    if line.marker() == ">" {
        return Some(None);
    }
    line.text.starts_with("> ").then(|| Some(line.skip(2)))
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

/// The alignments of a table's alignment row: `|`, then cells of `---`,
/// `:-:` or `--:`, each followed by `|`.
fn alignments(line: Line) -> Option<Vec<Align>> {
    let t = line.marker().strip_prefix('|')?.strip_suffix('|')?;
    t.split('|').map(|c| column_align(c.trim())).collect()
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

/// A list item's marker starting a line.
struct Marker {
    ordered: bool,
    number: u64,
    /// The marker's length.
    len: usize,
    /// The marker's and the space's after it, if one is.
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
    let space = after.starts_with(' ');
    (space || after.trim_end().is_empty()).then_some(Marker { ordered, number, len, width: len + usize::from(space) })
}

/// `---` on a line of its own.
fn thematic_break(line: Line) -> Option<Block> {
    (line.marker() == "---").then(|| Block { kind: BlockKind::ThematicBreak, span: line.start..line.end() })
}

/// `\newpage` on a line of its own.
fn page_break(line: Line) -> Option<Block> {
    (line.marker() == "\\newpage").then(|| Block { kind: BlockKind::PageBreak, span: line.start..line.end() })
}

/// The label `src[start..end]` holds: `Some(None)` if it is empty,
/// `Some(label)` if it is a space and `{#label}`, and `None` if it is
/// anything else.
fn lone_label(src: &str, start: usize, end: usize) -> Option<Option<(String, Span)>> {
    if start == end {
        return Some(None);
    }
    if !src[start..end].starts_with(' ') {
        return None;
    }
    let at = start + 1;
    let (name, e) = inline::braced_label(src, at)?;
    (e == end).then_some(Some((name, at..e)))
}

/// A command block's opener, as [`Parser::delimited`] reads it, for its
/// type to make its block of.
pub(crate) struct Opener {
    /// `@name(`.
    pub opening: Span,
    /// Its arguments, as far as they were read.
    pub args: Vec<Arg>,
    /// The label after them.
    pub label: Option<String>,
}

/// What a body of blocks holds: the document's, or a callout's.
#[derive(Default)]
pub(crate) struct Contents {
    /// Its `@title(…)`, in a command block that takes one.
    pub title: Option<Title>,
    pub blocks: Vec<Block>,
}

/// A command block's body, as its type's grammar reads it: line by line,
/// up to the line that closes the block, which only this recognizes.
pub(crate) struct Body<'a, 'o> {
    src: &'a str,
    /// The block's name, which its closer repeats: `@end(name)`.
    name: &'static str,
    /// The block around it, whose closer ends this one unclosed.
    around: Option<&'static str>,
    /// Where the next line to read starts; past the text when none is.
    next: usize,
    /// Where the grammar records its scopes and diagnostics.
    pub out: &'o mut Out,
    /// Its closer, `@end(name)`, once found.
    close: Option<Span>,
}

impl<'a> Body<'a, '_> {
    pub fn src(&self) -> &'a str {
        self.src
    }

    /// The span of the body's next line, without its line break; `None` at
    /// its end: the line that closes it or the block around it, or the end
    /// of the text.
    pub fn line(&mut self) -> Option<Span> {
        if self.close.is_some() || self.next > self.src.len() {
            return None;
        }
        let start = self.next;
        let end = self.src[start..].find('\n').map_or(self.src.len(), |n| start + n);
        if let Some(close) = closer(self.src, start..end, self.name, self.out) {
            self.close = Some(close);
            return None;
        }
        if self.around.is_some_and(|name| after_closer(&self.src[start..end], name).is_some()) {
            return None;
        }
        self.next = end + 1;
        Some(start..end)
    }

    /// The blocks an `@end(name)` line may close here.
    pub fn open_blocks(&self) -> Vec<&'static str> {
        self.around.into_iter().chain([self.name]).collect()
    }

    /// Reads the body's remaining lines, to its end: their span, from the
    /// next line's start to the last one's end. With none left, it is empty:
    /// where the closer starts, at the end of the text, or, before the
    /// closer of the block around it, at the end of the line before.
    pub fn rest(&mut self) -> Span {
        let start = self.next.min(self.src.len());
        let mut end = None;
        while let Some(line) = self.line() {
            end = Some(line.end);
        }
        match end {
            Some(end) => start..end,
            None if self.close.is_none() && self.next < self.src.len() => start - 1..start - 1,
            None => start..start,
        }
    }

    /// Goes on from the line after the one `at` is on: what the grammar
    /// read there took lines, to `at`.
    pub fn resume_after(&mut self, at: usize) {
        self.next = self.src[at..].find('\n').map_or(self.src.len() + 1, |n| at + n + 1);
    }
}

/// Where a command block's body stops.
struct Stop {
    /// The line it stops at, not read: its closer's, one closing the block
    /// around it, or the one past the last.
    line: usize,
    /// Its closer, if it stops there.
    close: Option<Span>,
}

/// What follows `@end(name)` starting `line`, if it starts so.
pub(crate) fn after_closer<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    line.strip_prefix("@end(")?.strip_prefix(name)?.strip_prefix(')')
}

/// The closer of the command block `name` that `line` is, if it is one:
/// `@end(name)` at its start, whose span this is. Anything after it on
/// the line, but spaces, is an error; it closes the block all the same.
fn closer(src: &str, line: Span, name: &str, out: &mut Out) -> Option<Span> {
    let rest = after_closer(&src[line.clone()], name)?;
    let close = line.start..line.end - rest.len();
    let after = rest.trim();
    if !after.is_empty() {
        let at = close.end + rest.len() - rest.trim_start().len();
        let d = Diagnostic::error(at..at + after.len(), format!("nothing may follow `@end({name})` on its line"));
        out.report(d.help("put what follows on a line of its own"));
    }
    Some(close)
}

/// The error for the `@title(…)` on `line`, in the command block `name`,
/// that isn't its first line: one comes after its content, or after its
/// title (`titled`).
fn misplaced_title(line: Line, name: &str, titled: bool) -> Diagnostic {
    let span = line.trimmed_span();
    if titled {
        return Diagnostic::error(span, format!("a {name} has one title")).help("remove this `@title(…)`");
    }
    Diagnostic::error(span, format!("a {name}'s title comes before its content"))
        .help(format!("move it to the line after `@{name}(…)`"))
}

/// The error for a line starting `@end(…)` outside any command block.
fn stray_end(line: Line) -> Diagnostic {
    let span = line.trimmed_span();
    Diagnostic::error(span, format!("`{}` closes nothing", line.marker()))
        .help("a command block starts with `@name(…)` and ends with `@end(name)`")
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
                BlockKind::Figure { .. } => "fig",
                BlockKind::Chart(_) => "chart",
                BlockKind::Plot(_) => "plot",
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
        parse(src).2.into_iter().map(|d| (&src[d.span.clone()], d.message)).collect()
    }

    #[test]
    fn sources_are_declared_at_the_start() {
        let src = "---\ntitle: T\n---\n@source(knuth84, type=book,\n  title=\"The TeXbook\", year=1984)\n\
                   @source(ams, type=report, title=@format(A *study*))\n\n# Intro\n\nText.";
        assert_eq!(kinds(src), ["source", "source", "h", "p"]);
        let (doc, _, diagnostics) = parse(src);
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
        // A quote holds text, where a source is none.
        assert_eq!(
            errors(src),
            [
                ("@source", "a source is declared at the document's start".into()),
                ("@source", "`@source(…)` is a block of its own".into()),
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
            ]
        );
        // Left open, it runs to the end, blank lines and all, and what it
        // holds isn't checked.
        assert_eq!(kinds("@source(b, title=\"open\n\n# H"), ["source"]);
    }

    #[test]
    fn front_matter() {
        let (doc, _, _) = parse("---\ntitle: \"A: B\"\ntoc: true\nempty:\nno-space:x\n# note: a\n---\n# H");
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
        let (doc, _, diagnostics) = parse(src);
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
        let (doc, _, diagnostics) = parse(&src);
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
    fn math_blocks() {
        let src = "@math()\nx^2\n@end(math)\n\n@math() {#eq-b}\na\nb\n@end(math)\n\n@math()\n@end(math)";
        let b = blocks(src);
        assert!(matches!(&b[0].kind, BlockKind::MathBlock { math, label: None, .. } if math == "x^2"));
        assert!(
            matches!(&b[1].kind, BlockKind::MathBlock { math, label, .. } if math == "a\nb" && label.as_deref() == Some("eq-b"))
        );
        // Empty, where its closer starts.
        let BlockKind::MathBlock { math, content, .. } = &b[2].kind else { panic!("{:?}", b[2]) };
        assert_eq!((math.as_str(), content.start), ("", src.rfind("@end").unwrap()));
        assert_eq!(&src[b[2].span.clone()], "@math()\n@end(math)");
        // `$$` opens no block.
        assert_eq!(kinds("$$\nx^2\n$$"), ["p"]);
        // Unclosed, or given arguments: still a formula, and an error.
        assert_eq!(kinds("@math()\nc"), ["math"]);
        assert_eq!(kinds("@math(x)\nc\n@end(math)"), ["math"]);
        assert_eq!(kinds("@math(\nc"), ["math"]);
    }

    #[test]
    fn rules_and_page_breaks() {
        assert_eq!(
            kinds("---\n\n***\n\n___\n\n- - -\n\n\\newpage\n\n\\pagebreak"),
            ["rule", "p", "p", "list", "page", "p"]
        );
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

    fn figure(b: &Block) -> &Figure {
        let BlockKind::Figure(f) = &b.kind else { panic!("{b:?}") };
        f
    }

    #[test]
    fn keys_are_checked_once_each() {
        // Each was looked for among every key before it.
        let keys: Vec<String> = (0..50_000).map(|i| format!("k{i}=\"x\"")).collect();
        for src in [format!("@source(s,\n{})", keys.join(",\n")), format!("See @cite(s, {}).", keys.join(", "))] {
            let t = std::time::Instant::now();
            crate::analyze(src.as_str());
            assert!(t.elapsed() < std::time::Duration::from_secs(5), "{:?}: {:?}", &src[..12], t.elapsed());
        }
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
    fn a_figures_format_closes_on_its_line() {
        // A `)` in its code closes nothing, and the `@format(` takes the
        // rest of its line: the figure is left open, to the end.
        let src = "@img(\"a.png\", caption=@format(`))`\ntext))";
        assert_eq!(errors(src), [("@img(", "`@img(` isn't closed".to_owned())], "what the figure holds isn't checked");
        assert_eq!(kinds(src), ["fig"]);
    }

    #[test]
    fn figures_stand_where_blocks_may() {
        let src = "@img(\"a.png\") {#a}\n\n@callout(note)\n@img(\"b.png\",\n  caption=\"B\")\n@end(callout)\n\nText\n@img(\"c.png\")";
        let (doc, _, diagnostics) = parse(src);
        assert_eq!(diagnostics, []);
        let BlockKind::Container { blocks: inner, .. } = &doc.blocks[1].kind else { panic!() };
        let f = figure(&inner[0]);
        assert_eq!(&src[f.path_span.clone()], "\"b.png\"");
        assert!(matches!(&f.caption, Some(Caption::Text { span, .. }) if src[span.clone()] == *"\"B\""));
        assert_eq!(figure(&doc.blocks[0]).label.as_deref(), Some("a"));
        // A line starting with it ends a paragraph.
        assert_eq!(kinds(src), ["fig", "box", "p", "fig"]);
        // In text, a list item's or a quote's too, it is no block.
        for text in ["See @img(\"a.png\").", "- @img(\"a.png\")", "> @img(\"a.png\")"] {
            assert!(!kinds(text).contains(&"fig"), "{text}");
            assert_eq!(crate::analyze(text).diagnostics()[0].message, "`@img(…)` is a block of its own", "{text}");
        }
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
            ("@img(\"a.png\"){#a}", &[("{#a}", "after an `@img(…)`, only a label may follow")]),
            ("@img(\"a.png\") and more", &[("and more", "after an `@img(…)`, only a label may follow")]),
            ("@img(\"a.png\") { #a}", &[("{ #a}", "after an `@img(…)`, only a label may follow")]),
            // Left open, it runs to the end, blank lines and all, and what
            // follows its path isn't checked.
            ("@img(\"a.png\",\n\nnext", &[("@img(", "`@img(` isn't closed")]),
        ];
        for (src, expected) in cases {
            let expected: Vec<(&str, String)> = expected.iter().map(|&(at, m)| (at, m.to_owned())).collect();
            assert_eq!(errors(src), expected, "{src}");
            // Still a figure, numbered while it is written.
            assert_eq!(kinds(src)[0], "fig", "{src}");
        }
        // What a caption holds, of one left open, isn't checked, first or not.
        for src in
            ["@img(\"a.png\", caption=@format(See @ref(nothing)),\n", "@img(caption=@format(See @ref(nothing)),\n"]
        {
            let found: Vec<String> = crate::analyze(src).diagnostics().iter().map(|d| d.message.clone()).collect();
            assert_eq!(found, ["`@img(` isn't closed"], "{src}");
        }
    }

    #[test]
    fn a_caption_holds_references_citations_and_footnotes() {
        let end = "\n\n[^n]: Note.";
        let source = "@source(a, type=book, title=\"A\")\n\n";
        for block in [
            "@img(\"a.png\", caption=CAPTION) {#x}",
            "@chart(\"a.csv\", x=\"m\", caption=CAPTION) {#x}\n@bar(\"v\")\n@end(chart)",
            "@plot(xmin=0, xmax=1, caption=CAPTION) {#x}\nf(x) = x\n@end(plot)",
        ] {
            for (caption, marks) in [
                ("@format(See *@ref(x)*, @cite(a, page=\"2\") and[^n])", 3),
                // A mark alone shows, so it is a caption.
                ("@format(@cite(a))", 1),
                ("@format([^n])", 1),
            ] {
                let src = format!("{source}{}{end}", block.replace("CAPTION", caption));
                let a = crate::analyze(src.as_str());
                assert_eq!(a.validate(), Ok(()), "{src}");
                let errors: Vec<_> = a.diagnostics().iter().filter(|d| d.is_error()).collect();
                assert!(errors.is_empty(), "{src}: {errors:?}");
                let mut found = 0;
                crate::ast::each_inline(&a.document().blocks, &mut |i| {
                    let mark = matches!(i.kind, InlineKind::Ref(_) | InlineKind::Cite(_) | InlineKind::FootnoteRef(_));
                    found += usize::from(mark);
                });
                assert_eq!(found, marks, "{src}");
            }
        }
        // One that refers to nothing is told as in any text.
        let src = "@img(\"a.png\", caption=@format(@ref(gone) @cite(gone)[^gone]))";
        assert_eq!(crate::analyze(src).diagnostics().iter().filter(|d| d.is_error()).count(), 3);
    }

    fn list(b: &Block) -> &List {
        let BlockKind::List(l) = &b.kind else { panic!("{b:?}") };
        l
    }

    #[test]
    fn quotes_need_a_marker_on_every_line() {
        // Its lines are one paragraph's; a lone `>` is an error.
        let src = "> a\n>\n> > c\nd";
        let b = blocks(src);
        assert_eq!(&src[b[0].span.clone()], "> a\n>\n> > c");
        let BlockKind::Quote(inner) = &b[0].kind else { panic!() };
        let [Block { kind: BlockKind::Paragraph(i), .. }] = &inner[..] else { panic!("{inner:?}") };
        assert_eq!(text(i), "a > c");
        assert!(matches!(&b[1].kind, BlockKind::Paragraph(_)));
        assert_eq!(errors(src), [(">", "a quote line is `> ` and text".into())]);
        assert_eq!(kinds(">no space"), ["p"]);
    }

    #[test]
    fn lists() {
        let src = "- a\n- [x] b\n- [ ]\n\n1. one\n2. two\n\n* star\n+ plus\n1) paren";
        let b = blocks(src);
        let l = list(&b[0]);
        assert!(l.tight && !l.ordered);
        assert_eq!(l.items.iter().map(|it| it.task).collect::<Vec<_>>(), [None, Some(true), Some(false)]);
        assert_eq!(&src[l.items[1].marker.clone()], "- [x]");
        assert_eq!(&src[l.items[1].span.clone()], "- [x] b");
        assert!(l.items[2].blocks.is_empty());
        let l = list(&b[1]);
        assert!(l.ordered && l.start == 1 && l.items.len() == 2);
        assert_eq!(kinds("* star\n+ plus\n1) paren\n- [X] big"), ["p", "list"]);
        // A marker alone, spaces of more than a byte after it.
        let src = "-\u{a0}\n-\n1.\u{3000}";
        let b = blocks(src);
        assert!(list(&b[0]).items.iter().all(|it| it.blocks.is_empty()));
        assert_eq!(list(&b[0]).items.iter().map(|it| &src[it.marker.clone()]).collect::<Vec<_>>(), ["-", "-"]);
        assert_eq!(&src[list(&b[1]).items[0].marker.clone()], "1.");
    }

    #[test]
    fn list_items_are_one_line_each() {
        let src = "- a\nlazy\n- b\n   deeper\n- c";
        let b = blocks(src);
        assert_eq!(kinds(src), ["list", "p", "list", "p", "list"]);
        let BlockKind::Paragraph(i) = &list(&b[2]).items[0].blocks[0].kind else { panic!() };
        assert_eq!(text(i), "b");
        // An indented line continues no item: it is an error, read as a
        // paragraph.
        let BlockKind::Paragraph(i) = &b[3].kind else { panic!() };
        assert_eq!(text(i), "deeper");
        assert_eq!(errors(src), [("   deeper", "a line starting with a space continues a paragraph".into())]);
    }

    #[test]
    fn a_line_starting_with_a_space_continues_a_paragraph() {
        let b = blocks("a\n  b\n  - c");
        let [Block { kind: BlockKind::Paragraph(i), .. }] = &b[..] else { panic!("{b:?}") };
        assert_eq!(text(i), "a b - c");
        assert!(errors("a\n  b").is_empty());
        // Nothing indented is a block.
        assert_eq!(kinds("- a\n  - b\n- c"), ["list", "p", "list"]);
        assert_eq!(kinds("- item\n  ```\n  code\n\n> q\n  > r"), ["list", "p", "quote", "p"]);
        // The backticks are text's, and open code there.
        let found: Vec<String> = errors("- item\n  ```\n  code").into_iter().map(|e| e.1).collect();
        assert_eq!(found, ["a line starting with a space continues a paragraph", "this code isn't closed on its line"]);
        // Nor does an indented `@code(…)` open a code block.
        assert_eq!(kinds("- item\n  @code()\n  x"), ["list", "p"]);
    }

    #[test]
    fn loose_lists_and_nesting() {
        let l = blocks("- a\n\n- b\n- c")[0].clone();
        let l = list(&l);
        assert!(!l.tight);
        assert_eq!(l.items.len(), 3);
        assert!(list(&blocks("- a\n- b\n\nafter")[0]).tight);
        assert_eq!(kinds("- a\n\n1. b"), ["list", "list"]);
    }

    fn table(b: &Block) -> &Table {
        let BlockKind::Table(t) = &b.kind else { panic!("{b:?}") };
        t
    }

    #[test]
    fn tables() {
        // A `|` in code, math or a command, or written `\|`, splits no
        // cell.
        let src =
            "| Tool | Time |\n|------|-----:|\n| `a|b` $c|d$ e\\|f | 1.2s |\n| < | ^ |\n: Speeds {#tbl-speed}\nafter";
        let b = blocks(src);
        let t = table(&b[0]);
        assert_eq!(t.aligns, [Align::Left, Align::Right]);
        assert_eq!(text(&t.header[0].content), "Tool");
        assert_eq!(&src[t.header[0].span.clone()], "Tool");
        assert!(matches!(&t.rows[0][0].content[0].kind, InlineKind::Code { code, .. } if code == "a|b"));
        assert_eq!(text(&t.rows[0][0].content), "a|b c|d e|f");
        assert_eq!((t.rows[1][0].merge, t.rows[1][1].merge), (Merge::Left, Merge::Up));
        assert_eq!(text(t.caption.as_ref().unwrap()), "Speeds");
        assert_eq!(t.label.as_deref(), Some("tbl-speed"));
        assert_eq!(&src[b[0].span.clone()], &src[..src.len() - 6]);
        assert!(matches!(b[1].kind, BlockKind::Paragraph(_)));
        // Nor does one in a link's address.
        let t = blocks("| [x](a|b) | c |\n|---|---|");
        assert!(matches!(&table(&t[0]).header[0].content[0].kind, InlineKind::Link { url, .. } if url == "a|b"));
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
        let src = "Rin\n: A language\n: Short\n\nrinc\n: Its compiler\n\nAfter";
        let b = blocks(src);
        assert_eq!(
            def_items(&b[0]),
            [
                ("Rin".to_owned(), vec!["A language".to_owned(), "Short".to_owned()]),
                ("rinc".to_owned(), vec!["Its compiler".to_owned()]),
            ]
        );
        // A definition is one line.
        assert_eq!(kinds("Rin\n: A\n    more"), ["defs", "p"]);
        let BlockKind::DefList(items) = &b[0].kind else { panic!() };
        assert_eq!(&src[items[0].defs[0].marker.clone()], ": ");
        assert!(matches!(b[1].kind, BlockKind::Paragraph(_)));
        // The definition must be right under its term.
        assert_eq!(kinds("Term\n\n: def"), ["p", "p"]);
    }

    #[test]
    fn callouts() {
        let src = "@callout(theorem) {#thm-p}\n@title(Pythagoras *a*)\n$a^2 + b^2 = c^2$\n\n\
                   @callout(proof)\nTrivial.\n@end(callout)\n@end(callout)\nafter";
        let b = blocks(src);
        let BlockKind::Container { kind, title: Some(title), label, blocks: inner } = &b[0].kind else { panic!() };
        assert_eq!(
            (*kind, text(&title.content).as_str(), label.as_deref()),
            (Some(ContainerKind::Theorem), "Pythagoras a", Some("thm-p"))
        );
        assert_eq!(&src[title.span.clone()], "@title(Pythagoras *a*)");
        assert!(matches!(&inner[1].kind, BlockKind::Container { kind: Some(ContainerKind::Proof), title: None, .. }));
        assert_eq!(&src[b[0].span.clone()], &src[..src.len() - 6]);
        assert!(matches!(b[1].kind, BlockKind::Paragraph(_)));
    }

    #[test]
    fn callouts_are_strict() {
        let src = "text\n@callout(tip)\nopen";
        let b = blocks(src);
        assert!(
            matches!(&b[1].kind, BlockKind::Container { kind: Some(ContainerKind::Tip), blocks, .. } if blocks.len() == 1)
        );
        assert_eq!(b[1].span.end, src.len());
        assert_eq!(errors(src), [("@callout", "`@callout(…)` isn't closed".to_owned())]);
        // A word that names no kind is an error: the callout still holds
        // its blocks. The kind's case doesn't matter.
        assert_eq!(kinds("@callout(nope)\nx\n@end(callout)"), ["box"]);
        assert!(matches!(&blocks("@callout(nope)\nx\n@end(callout)")[0].kind, BlockKind::Container { kind: None, .. }));
        assert!(matches!(
            &blocks("@callout(Note)\nx\n@end(callout)")[0].kind,
            BlockKind::Container { kind: Some(ContainerKind::Note), .. }
        ));
        // A callout holds what opens in it till it closes.
        assert_eq!(kinds("@callout(note)\n@code()\n@end(callout)\nx"), ["box"]);
        let errors = |src: &str| -> Vec<String> {
            parse(src).2.into_iter().map(|d| format!("{}: {}", &src[d.span.clone()], d)).collect()
        };
        let kinds = ContainerKind::ALL.map(|k| k.name()).join(", ");
        assert_eq!(
            errors("@callout(nope)\nx\n@end(callout)"),
            [format!("nope: there is no `@callout(nope)`; the kinds are {kinds}")]
        );
        for (src, at) in [("@callout()", "@callout("), ("@callout(\"note\")", "\"note\""), ("@callout(k=v)", "k=v")] {
            assert_eq!(
                errors(&format!("{src}\nx\n@end(callout)")),
                [format!("{at}: a callout starts with its kind: `@callout(note)`; the kinds are {kinds}")]
            );
        }
        assert_eq!(
            errors("@callout(tip, title=\"T\")\nx\n@end(callout)"),
            ["title=\"T\": a callout takes its kind only; write its title on the line after, as `@title(…)`"]
        );
    }

    #[test]
    fn a_title_comes_first_in_its_callout() {
        // Blank lines may come before it, and it is read as any text is.
        let src = "@callout(proof)\n\n@title(Of @ref(thm), $x$)\nText.\n@end(callout)";
        let b = blocks(src);
        let BlockKind::Container { title: Some(title), blocks: inner, .. } = &b[0].kind else { panic!() };
        assert!(title.content.iter().any(|i| matches!(i.kind, InlineKind::Ref(_))));
        assert!(title.content.iter().any(|i| matches!(i.kind, InlineKind::Math { .. })));
        assert_eq!(inner.len(), 1);
        assert_eq!(errors(src), []);
        // After its content, or after a title, it is an error, its line left
        // out: it ends the paragraph before it.
        let src = "@callout(note)\nText\n@title(T)\n@end(callout)";
        let BlockKind::Container { title: None, blocks: inner, .. } = &blocks(src)[0].kind else { panic!() };
        let BlockKind::Paragraph(p) = &inner[0].kind else { panic!() };
        assert_eq!((inner.len(), text(p).as_str()), (1, "Text"));
        assert_eq!(errors(src), [("@title(T)", "a callout's title comes before its content".to_owned())]);
        let src = "@callout(note)\n@title(A)\n@title(B)\n@end(callout)";
        let BlockKind::Container { title: Some(title), blocks: inner, .. } = &blocks(src)[0].kind else { panic!() };
        assert_eq!((text(&title.content).as_str(), inner.len()), ("A", 0));
        assert_eq!(errors(src), [("@title(B)", "a callout has one title".to_owned())]);
        // A nested callout's title is its own.
        let src = "@callout(theorem)\n@title(T)\n@callout(proof)\n@title(P)\n@end(callout)\n@end(callout)";
        assert_eq!(errors(src), []);
        // Outside a callout it is no command.
        assert_eq!(crate::analyze("@title(T)").diagnostics()[0].message, "`@title(…)` goes in a callout");
    }

    #[test]
    fn a_title_is_one_line_of_text() {
        let title = |src: &str| -> Option<String> {
            let b = blocks(src);
            let BlockKind::Container { title, .. } = &b[0].kind else { panic!() };
            title.as_ref().map(|t| text(&t.content))
        };
        let src = "@callout(note)\n@title(T) x\n@end(callout)";
        assert_eq!(title(src).as_deref(), Some("T"));
        assert_eq!(errors(src), [("x", "nothing may follow `@title(…)` on its line".to_owned())]);
        // Its first `)` outside code, math, commands and links' addresses
        // that closes no `(` there ends it.
        let src = "@callout(note)\n@title(A $f(x)$ @ref(r) (b))\n@end(callout)";
        assert_eq!(title(src).as_deref(), Some("A f(x) @r (b)"));
        assert_eq!(errors(src), []);
        // A link's address's `)` is the link's; one in its text is escaped.
        let src = "@callout(note)\n@title([site](https://example.com/a_(b)))\n@end(callout)";
        assert_eq!(title(src).as_deref(), Some("site"));
        assert_eq!(errors(src), []);
        let src = "@callout(note)\n@title([a\\)b](https://example.com))\n@end(callout)";
        assert_eq!(title(src).as_deref(), Some("a)b"));
        assert_eq!(errors(src), []);
        // One left open is none, and what it holds isn't checked.
        let src = "@callout(note)\n@title(*T @nope\n@end(callout)";
        assert_eq!(title(src), None);
        assert_eq!(errors(src), [("@title(", "`@title(` isn't closed on its line".to_owned())]);
        let src = "@callout(note)\n@title( )\n@end(callout)";
        assert_eq!(title(src).as_deref(), Some(" "));
        assert_eq!(errors(src), [("@title( )", "a title holds text".to_owned())]);
        assert_eq!(errors("@callout(note)\n@title()\n@end(callout)"), [("@title()", "a title holds text".to_owned())]);
        // A footnote's mark alone shows: it is a title.
        assert_eq!(errors("@callout(note)\n@title([^n])\n@end(callout)\n\n[^n]: N."), []);
    }

    #[test]
    fn parentheses_balance_in_a_title() {
        let title = |t: &str| {
            let src = format!("@callout(note)\n@title({t}\n@end(callout)");
            let (doc, _, diagnostics) = parse(&src);
            let BlockKind::Container { title, .. } = &doc.blocks[0].kind else { panic!() };
            let found = diagnostics.iter().map(|d| (src[d.span.clone()].to_owned(), d.message.clone())).collect();
            (title.as_ref().map(|t| text(&t.content)), found)
        };
        let read = |t: &str| {
            let (read, found): (_, Vec<(String, String)>) = title(t);
            assert_eq!(found, [], "{t}");
            read.unwrap()
        };
        assert_eq!(read("Time (ms))"), "Time (ms)");
        assert_eq!(read("f(g(x), (y)) and ())"), "f(g(x), (y)) and ()");
        // Escaped, neither opens nor closes; a pair is escaped whole.
        assert_eq!(read("a\\) b\\( (c\\)))"), "a) b( (c))");
        // Styles, brackets and what is no link hold none apart.
        assert_eq!(read("*(a* b) [c (d](e f)) {red}(g{/}))"), "(a b) [c (d](e f)) (g)");
        // What a scope of its own holds isn't counted.
        assert_eq!(read("`(` $\"(\"$ [a](b\\)c) \\@x(y))"), "( \"(\" a @x(y)");
        let unclosed = |t: &str| {
            let (read, found) = title(t);
            assert_eq!(read, None, "{t}");
            assert_eq!(found, [("@title(".to_owned(), "`@title(` isn't closed on its line".to_owned())], "{t}");
        };
        unclosed("Range (0, 1])");
        unclosed("Results (draft\\))");
        unclosed("((((");
        let (read, found) = title("a) b)");
        assert_eq!(read.as_deref(), Some("a"));
        assert_eq!(found, [("b)".to_owned(), "nothing may follow `@title(…)` on its line".to_owned())]);
    }

    #[test]
    fn a_parenthesis_left_open_is_explained() {
        let help = |src: &str| -> Vec<(String, String)> {
            let found = parse(src).2.into_iter();
            found.map(|d| (src[d.span].to_owned(), d.help.unwrap_or_default())).collect()
        };
        let explained = "end it with `)`; a `(` in its text needs a `)` of its own, or is written `\\(`";
        assert_eq!(help("@callout(note)\n@title(a (b)\n@end(callout)"), [("@title(".into(), explained.into())]);
        for src in ["@img(\"a\", caption=@format((0, 1]))", "@img(\"a\", caption=@format((0, 1])"] {
            assert_eq!(help(src), [("@img(".into(), explained.into())], "{src}");
        }
        assert_eq!(
            help("@chart(\"a\", x=\"b\", caption=@format((a)\n@end(chart)"),
            [("@chart(".into(), explained.into())]
        );
        assert_eq!(help("@cite(a, page=@format((1))"), [("@cite(".into(), explained.into())]);
        assert_eq!(help("@img(\"a (b\""), [("@img(".into(), "end it with `)`".into())]);
    }

    #[test]
    fn parentheses_are_read_once_however_they_nest() {
        let n = 200_000;
        for (inside, closed) in [
            (format!("{}{}", "(".repeat(n), ")".repeat(n)), true),
            ("(".repeat(n), false),
            ("()".repeat(n), true),
            ("[(".repeat(n), false),
        ] {
            let src = format!("@callout(note)\n@title({inside})\n@end(callout)");
            let t = std::time::Instant::now();
            assert_eq!(parse(&src).2.is_empty(), closed);
            assert!(t.elapsed() < std::time::Duration::from_secs(5), "{:?}", t.elapsed());
        }
    }

    /// What each block of `src` is, those a callout holds in brackets, and
    /// its errors: what each is at, and its message.
    fn outline(src: &str) -> (String, Vec<(String, String)>) {
        fn shown(blocks: &[Block]) -> String {
            let one = |b: &Block| match &b.kind {
                BlockKind::Container { blocks, .. } => format!("[{}]", shown(blocks)),
                BlockKind::Paragraph(inlines) => text(inlines),
                BlockKind::Figure(_) => "fig".into(),
                BlockKind::Chart(c) => format!("chart {}", c.series.len()),
                BlockKind::Plot(p) => format!("plot {}", p.functions.len()),
                BlockKind::MathBlock { math, .. } => format!("math {math:?}"),
                BlockKind::CodeBlock { code, .. } => format!("code {code:?}"),
                BlockKind::Source(_) => "source".into(),
                _ => "other".into(),
            };
            blocks.iter().map(one).collect::<Vec<_>>().join(", ")
        }
        let a = crate::analyze(src);
        assert_eq!(a.validate(), Ok(()), "{src:?}");
        let errors = a.diagnostics().iter().map(|d| (src[d.span.clone()].to_owned(), d.message.clone())).collect();
        (shown(&a.document().blocks), errors)
    }

    #[test]
    fn an_end_line_closes_past_unclosed_content() {
        // What is left open in a callout, what it reads as, and the one
        // error for it.
        for (inside, reads, at) in [
            ("@math()", "math \"\"", "@math"),
            ("@math() {#e}\nx^2\n\n(a \"b", "math \"x^2\\n\\n(a \\\"b\"", "@math"),
            ("@math(", "math \"\"", "@math("),
            ("@math(a, [b,\nc", "math \"\"", "@math("),
            ("@chart(\"a.csv\", x=\"m\")\n@bar(\"v\")", "chart 1", "@chart"),
            ("@chart(\"a.csv\", x=\"m\")\n@bar(\"v\",\n\n  label=\"w", "chart 1", "@chart"),
            ("@chart(\"a.csv\", x=\"m\"\n@bar(\"v\")", "chart 0", "@chart("),
            ("@plot(xmin=0, xmax=1)\nf(x) = (x", "plot 1", "@plot"),
            ("@plot(xmin=0,\n  xmax=1", "plot 0", "@plot("),
            ("@code(rust", "code \"\"", "@code("),
            ("@img(\"a.png\"", "fig", "@img("),
            ("@img(\"a.png\",\n\n  caption=\"A\\\\", "fig", "@img("),
            ("@img(\"a.png\", caption=\"A\nb", "fig", "@img("),
            ("@img(\"a.png\", caption=@format((A)\nb", "fig", "@img("),
            ("@img(\"a.png\", width=[1, @org(\"b\",\n\n2", "fig", "@img("),
            ("@img(\"a.png\", ! (\\\nb", "fig", "@img("),
        ] {
            let message =
                if at.ends_with('(') { format!("`{at}` isn't closed") } else { format!("`{at}(…)` isn't closed") };
            let error = vec![(at.to_owned(), message)];
            let src = format!("@callout(note)\nIn\n\n{inside}\n@end(callout)\nAfter *it*");
            assert_eq!(outline(&src), (format!("[In, {reads}], After it"), error.clone()), "{src}");
            // As deep as callouts nest, the innermost closes.
            let src = format!("@callout(note)\n@callout(tip)\n{inside}\n\n@end(callout)\nx\n@end(callout)\ny");
            let (read, errors) = outline(&src);
            assert!(read.starts_with("[[") && read.ends_with("], x], y"), "{src}: {read}");
            assert_eq!(errors, error, "{src}");
        }
        // A source, out of place there too.
        let (read, errors) = outline("@callout(note)\n@source(k, title=\"T\n@end(callout)\nx");
        assert_eq!(read, "[source], x");
        assert_eq!(errors.last(), Some(&("@source(".to_owned(), "`@source(` isn't closed".to_owned())));
    }

    #[test]
    fn a_blocks_own_end_line_closes_its_open_arguments() {
        for (open, end, reads) in [
            ("@math(", "math", "math \"\""),
            ("@math(a, \"b\nx^2", "math", "math \"\""),
            ("@code(rust\nlet x;", "code", "code \"\""),
            ("@chart(\"a.csv\", x=\"m\"\n@bar(\"v\")", "chart", "chart 0"),
            ("@plot(xmin=0,\n  xmax=1", "plot", "plot 0"),
            ("@callout(note\nx", "callout", "[]"),
        ] {
            let name = open.split('(').next().unwrap();
            let error = vec![(format!("{name}("), format!("`{name}(` isn't closed"))];
            let src = format!("{open}\n@end({end})\nAfter");
            assert_eq!(outline(&src), (format!("{reads}, After"), error.clone()), "{src}");
            let src = format!("@callout(tip)\n{open}\n@end({end})\nIn\n@end(callout)\nAfter");
            assert_eq!(outline(&src), (format!("[{reads}, In], After"), error), "{src}");
        }
        // A series left open ends at its chart's closer.
        assert_eq!(
            outline("@chart(\"a.csv\", x=\"m\")\n@bar(\"v\",\n nope !\n@end(chart)\nAfter"),
            ("chart 1, After".into(), vec![("@bar(".into(), "`@bar(` isn't closed".into())])
        );
    }

    #[test]
    fn an_end_line_in_code_is_code() {
        let unclosed = |name: &str| (format!("@{name}"), format!("`@{name}(…)` isn't closed"));
        assert_eq!(
            outline("@callout(note)\n@code()\nx\n@end(callout)\ny"),
            ("[code \"x\\n@end(callout)\\ny\"]".into(), vec![unclosed("callout")])
        );
        assert_eq!(
            outline("@callout(note)\n@code()\n@end(callout)\n@end(code)\n@end(callout)\ny"),
            ("[code \"@end(callout)\"], y".into(), vec![])
        );
    }

    #[test]
    fn an_end_line_closes_the_nearest_block_of_its_name() {
        // One closer for two callouts is the inner one's.
        let (read, errors) = outline("@callout(note)\na\n\n@callout(tip)\nb\n@end(callout)\nc");
        assert_eq!(read, "[a, [b], c]");
        assert_eq!(errors, [("@callout".into(), "`@callout(…)` isn't closed".into())]);
        // Not one of a block that isn't open, nor one off the margin.
        for line in ["@end(chart)", "@end(callouts)", "@end(callout", " @end(callout)", "x @end(callout)"] {
            let src = format!("@callout(note)\n@img(\"a.png\"\n{line}\n@end(callout)\nAfter");
            let (read, errors) = outline(&src);
            assert_eq!((read.as_str(), errors.len()), ("[fig], After", 1), "{src}: {errors:?}");
        }
        // With no block around it, what is left open runs to the end.
        for open in ["@img(\"a.png\"", "@math()", "@source(k,"] {
            let (read, errors) = outline(&format!("{open}\n@end(callout)\n\nAfter"));
            assert!(!read.contains(", After") && errors.len() == 1, "{open}: {read} {errors:?}");
        }
    }

    #[test]
    fn content_left_open_is_passed_over_once() {
        let n = 20_000;
        for (src, blocks) in [
            ("@callout(note)\n@img(\"a\n\n@end(callout)\n".repeat(n), n),
            ("@callout(note)\n@math()\n(\n@end(callout)\n".repeat(n), n),
            (format!("@callout(note)\n{}@end(callout)", "@img(\"a.png\")\n".repeat(n)), 1),
            (format!("@callout(note)\n@img(\"a\n{}", "@end(chart)\n".repeat(n)), 1),
            (format!("{}@img(\"a\n{}", "@callout(note)\n".repeat(50), "\\\n".repeat(n)), 1),
        ] {
            let t = std::time::Instant::now();
            assert_eq!(crate::analyze(src.as_str()).document().blocks.len(), blocks);
            assert!(t.elapsed() < std::time::Duration::from_secs(5), "{:?}", t.elapsed());
        }
    }

    #[test]
    fn unclosed_code_and_math_are_errors() {
        let errors = |src: &str| -> Vec<String> {
            parse(src).2.into_iter().map(|d| format!("{}: {}", &src[d.span.clone()], d.message)).collect()
        };
        assert_eq!(errors("@code(rust)\nfn x"), ["@code: `@code(…)` isn't closed"]);
        assert_eq!(errors("@code()\nx\n@end(code)"), Vec::<String>::new());
        assert_eq!(errors("@math()\nx^2"), ["@math: `@math(…)` isn't closed"]);
        assert_eq!(errors("@math()\nx\n@end(math) junk"), ["junk: nothing may follow `@end(math)` on its line"]);
        assert_eq!(errors("@math() junk\nx\n@end(math)"), ["junk: after an `@math(…)`, only a label may follow"]);
        assert_eq!(errors("@math(x, y=1)\nx\n@end(math)"), ["x, y=1: `@math()` takes nothing"]);
        assert_eq!(errors("@math(\nx"), ["@math(: `@math(` isn't closed"]);
        // Its closer forgotten, a formula holds the next one's opener.
        let src = "@math()\nx\n\n@math()\ny\n@math()\n@end(math)";
        let nested = "@math: a formula can't open inside another";
        assert_eq!(errors(src), [nested, nested]);
    }

    #[test]
    fn rows_must_fit_their_table() {
        let errors = |src: &str| -> Vec<String> {
            parse(src).2.into_iter().map(|d| format!("{}: {}", &src[d.span.clone()], d.message)).collect()
        };
        assert_eq!(errors("| a | b |\n|---|---|\n| 1 |"), ["| 1 |: this row has 1 cells; the table has 2"]);
        assert_eq!(
            errors("| a | b |\n|---|---|\n| 1 | 2"),
            ["| 1 | 2: a table row starts and ends with `|`, and its last `|` closes its last cell"]
        );
        assert_eq!(errors("| a | b |\n|---|\n| 1 | 2 |"), ["|---|: this row has 1 cells; the header has 2"]);
        assert_eq!(errors("| a | b |\n|---|---|\n| 1 | 2 |\n\n| x |"), Vec::<String>::new());
    }

    #[test]
    fn footnote_definitions() {
        let src = "See[^a].\n\n[^a]: First\nafter";
        let b = blocks(src);
        let BlockKind::FootnoteDef { id, blocks: inner } = &b[1].kind else { panic!() };
        assert_eq!((id.as_str(), inner.len()), ("a", 1));
        assert_eq!(&src[b[1].span.clone()], "[^a]: First");
        assert_eq!(b.len(), 3);
        assert_eq!(kinds("[^a]:x"), ["p"]);
    }

    #[test]
    fn blocks_start_at_the_margin() {
        assert_eq!(kinds(" - a\n\n > q\n\n ---\n\n @callout(note)\n x"), ["p", "p", "p", "p"]);
        assert_eq!(kinds("\t# tab"), ["p"]);
    }

    /// How many callouts deep `blocks` nest, and the text of the
    /// innermost paragraph.
    fn depth(blocks: &[Block]) -> (usize, String) {
        let mut deepest = (0, String::new());
        for b in blocks {
            let here = match &b.kind {
                BlockKind::Container { blocks: bs, .. } => {
                    let (d, t) = depth(bs);
                    (d + 1, t)
                }
                BlockKind::Paragraph(i) => (0, text(i)),
                _ => (0, String::new()),
            };
            if here.0 >= deepest.0 {
                deepest = here;
            }
        }
        deepest
    }

    fn nested(n: usize) -> String {
        format!("{}x\n{}", "@callout(note)\n".repeat(n), "@end(callout)\n".repeat(n))
    }

    #[test]
    fn callouts_nest_at_most_max_nesting_deep() {
        let too_deep = format!("callouts nest at most {MAX_NESTING} deep");
        for n in [MAX_NESTING - 1, MAX_NESTING] {
            let src = nested(n);
            assert_eq!(depth(&blocks(&src)).0, n, "{n}");
            assert_eq!(errors(&src), [], "{n}");
        }
        // What is too deep is read as text, commands and all, to its
        // `@end(callout)`.
        let src = nested(MAX_NESTING + 1);
        let (doc, _, diagnostics) = parse(&src);
        assert_eq!(depth(&doc.blocks), (MAX_NESTING, "@callout(note) x @end(callout)".to_owned()));
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        assert_eq!(diagnostics[0].message, too_deep);
    }

    #[test]
    fn markers_hold_text_not_blocks() {
        let b = blocks("> - x\n\n- > y\n\n[^n]: 1. z");
        let BlockKind::Quote(q) = &b[0].kind else { panic!() };
        let BlockKind::Paragraph(i) = &q[0].kind else { panic!() };
        assert_eq!(text(i), "- x");
        let BlockKind::Paragraph(i) = &list(&b[1]).items[0].blocks[0].kind else { panic!() };
        assert_eq!(text(i), "> y");
        let BlockKind::FootnoteDef { blocks: f, .. } = &b[2].kind else { panic!() };
        let BlockKind::Paragraph(i) = &f[0].kind else { panic!() };
        assert_eq!(text(i), "1. z");
    }

    #[test]
    fn blocks_nested_thousands_deep_are_an_error_not_a_crash() {
        let (doc, _, diagnostics) = parse(&nested(10_000));
        assert_eq!(depth(&doc.blocks).0, MAX_NESTING);
        assert_eq!(diagnostics.len(), 1, "{:?}", &diagnostics[..1]);
        for src in
            [format!("{}x", "> ".repeat(10_000)), format!("{}x", ["> ", "- ", "1. ", "[^n]: "].repeat(2_500).concat())]
        {
            let (doc, _, diagnostics) = parse(&src);
            assert_eq!(doc.blocks.len(), 1);
            assert_eq!(diagnostics, []);
        }
    }

    fn labels(src: &str) -> Vec<(String, &str)> {
        crate::analyze(src).document().labels.clone().into_iter().map(|l| (l.name, &src[l.span])).collect()
    }

    #[test]
    fn every_kind_of_label_is_found_where_written() {
        let src = "# A {#sec-a}\n\n@callout(theorem) {#thm}\n@title(T)\n@math() {#eq}\nx\n@end(math)\n@end(callout)\n\n\
                   | h |\n|---|\n| 1 |\n: Cap {#tbl}\n\n@img(\"x.png\", caption=\"{#no}\") {#fig}\n\n\
                   @callout(note)\n@img(\"y.png\",\n  width=\"5cm\") {#boxed}\n@end(callout)";
        let found = labels(src);
        let names: Vec<&str> = found.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["sec-a", "thm", "eq", "tbl", "fig", "boxed"]);
        assert_eq!(found[0].1, "{#sec-a}");
        assert_eq!(found[2].1, "{#eq}");
        assert_eq!(found[4].1, "{#fig}");
    }

    #[test]
    fn a_malformed_label_is_an_error() {
        let src = "# Title {#a b}\n\n@callout(note) {#}\nx\n@end(callout)\n\n| h |\n|---|\n| 1 |\n: Cap {#c!}\n\n# Fine {#ok}";
        let found: Vec<&str> = crate::analyze(src).diagnostics().iter().map(|d| &src[d.span.clone()]).collect();
        assert_eq!(found, ["{#a b}", "{#}", "{#c!}"]);
    }

    #[test]
    fn a_label_in_a_title_is_not_the_label() {
        // The heading's own label is the last; text before it stays text.
        let src = "# Use {#x} like this {#real}";
        assert_eq!(labels(src), [("real".to_owned(), "{#real}")]);
    }

    fn diags(src: &str) -> Vec<(crate::Severity, &str)> {
        crate::analyze(src).diagnostics().iter().cloned().map(|d| (d.severity, &src[d.span])).collect()
    }

    #[test]
    fn inline_formulas_report_at_their_place() {
        use crate::Severity;
        assert_eq!(diags("a $x + (y$ b"), [(Severity::Error, "(")]);
        assert_eq!(diags("a $@(x)$"), [(Severity::Warning, "@(x)")]);
        assert!(diags("a $x^2$ and $y$").is_empty());
    }

    #[test]
    fn display_formulas_report_across_lines() {
        let src = "@callout(note)\n@math()\na = b\n+ @nope\n@end(math)\n@end(callout)";
        assert_eq!(diags(src), [(crate::Severity::Error, "@nope")]);
    }

    #[test]
    fn formulas_anywhere_are_checked() {
        // (The footnote nothing refers to is a warning.)
        let src = "- item $(x$\n\n| h |\n|---|\n| $(y$ |\n\n[^n]: note $(z$";
        let errors = diags(src).into_iter().filter(|d| d.0 == crate::Severity::Error).count();
        assert_eq!(errors, 3, "{:?}", diags(src));
    }

    #[test]
    fn a_lone_dollar_is_an_error() {
        let src = "Costs $5 today.\n\nAnd \\$6, `$x` in code, and $$ here.\n\n$a$ fine.";
        let d = crate::analyze(src).diagnostics().to_vec();
        let found: Vec<(&str, &str)> = d.iter().map(|d| (&src[d.span.clone()], d.message.as_str())).collect();
        assert_eq!(
            found,
            [("$", "this `$` opens a formula that isn't closed on its line"), ("$$", "`$$` holds no formula")]
        );
    }

    #[test]
    fn what_a_formula_left_open_holds_isnt_checked() {
        assert_eq!(diags("@math()\n(x\n"), [(crate::Severity::Error, "@math")]);
        assert_eq!(diags("a $(x"), [(crate::Severity::Error, "$")]);
    }

    #[test]
    fn each_formula_carries_its_parse() {
        use crate::ast::{BlockKind, InlineKind, each_block, each_inline};
        use crate::math::{self, Mode};
        let a = crate::analyze("a $x^2$ b\n\n@math()\n(a\n+ b\n@end(math)");
        let doc = a.document();
        let mut found = Vec::new();
        each_inline(&doc.blocks, &mut |i| {
            if let InlineKind::Math { math, formula, .. } = &i.kind {
                found.push((**formula == math::parse(math, Mode::Inline), math.clone()));
            }
        });
        each_block(&doc.blocks, &mut |b| {
            if let BlockKind::MathBlock { math, formula, .. } = &b.kind {
                found.push((*formula == math::parse(math, Mode::Display), math.clone()));
            }
        });
        assert_eq!(found, [(true, "x^2".to_owned()), (true, "(a\n+ b".to_owned())]);
    }
}
