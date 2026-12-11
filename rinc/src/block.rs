//! Block parsing.
//!
//! The parser reads the document's lines forward, once. A block starts at
//! the start of a line; a line starting with a space only continues a
//! paragraph. Blocks that are scopes (front matter, code, math, `:::`
//! containers, `@source(…)`, `@img(…)` and command blocks) find their own
//! end: each reads its lines to its closer, or to the end of the document
//! when nothing closes it, and what holds it can't close before it does.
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
//! Only a line at the margin starting `@end(name)`, the block's own name,
//! closes it, and only where its body's grammar is between what it reads.
//!
//! Spans point into the source, as every line keeps its offset there.

use crate::ast::*;
use crate::commands::{Place, Syntax, line_command};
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
    let mut p = Parser { src, lines, out, depth: 0 };
    let (front_matter, first) = p.front_matter();
    let (blocks, _, _) = p.blocks(first, false);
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
    /// How many containers hold the lines being read.
    depth: usize,
}

impl<'a> Parser<'a> {
    fn report(&mut self, d: Diagnostic) {
        self.out.report(d);
    }

    /// The content of a scope whose delimiters are lines `open` and
    /// `close`: the lines between, or, without one, the empty span at the
    /// start of `close`. Nothing closing it, its lines run to the end.
    fn between(&self, open: usize, close: Option<usize>) -> Span {
        let start = self.lines.get(open + 1).map_or(self.src.len(), |l| l.start);
        match close {
            Some(c) if c == open + 1 => start..start,
            Some(c) => start..self.lines[c - 1].end(),
            None => start..self.src.len(),
        }
    }

    /// Where a block from line `i` to `last`, or the end, ends.
    fn end_of(&self, last: Option<usize>) -> usize {
        last.map_or(self.src.len(), |l| self.lines[l].end())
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
        let content = self.between(0, Some(close));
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

    /// The blocks from line `i`: to the `:::` closing them `in_container`,
    /// else to the end. Returns them, the line after them, and the closing
    /// line, if one closes them.
    fn blocks(&mut self, mut i: usize, in_container: bool) -> (Vec<Block>, usize, Option<usize>) {
        let mut blocks = Vec::new();
        while i < self.lines.len() {
            let line = self.lines[i];
            if line.is_blank() {
                i += 1;
                continue;
            }
            if in_container && line.marker() == ":::" {
                return (blocks, i + 1, Some(i));
            }
            if line_command(line.text).is_some_and(|c| c.name == "end") {
                // A closer outside any command block: no block.
                self.report(stray_end(line));
                i += 1;
                continue;
            }
            let (block, next) = self.block(i);
            blocks.push(block);
            i = next.max(i + 1);
        }
        (blocks, self.lines.len(), None)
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
        if let Some(b) = self.code_block(i) {
            return b;
        }
        if let Some(b) = self.math_block(i) {
            return b;
        }
        if let Some(b) = self.container(i) {
            return b;
        }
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
        if line.marker().starts_with(":::") {
            let d = stray_container(line);
            self.report(d);
        }
        self.paragraph(i)
    }

    /// A container nested too deep, from line `i` to the `:::` closing it:
    /// an error, and its lines read as a paragraph's, markers and all. The
    /// containers in it count only to find that `:::`.
    fn too_deep(&mut self, i: usize) -> (Block, usize) {
        let line = self.lines[i];
        let d = Diagnostic::error(line.trimmed_span(), format!("containers nest at most {MAX_NESTING} deep"))
            .help("what nests deeper is read as text");
        self.report(d);
        let mut depth = 0usize;
        let close = (i + 1..self.lines.len()).find(|&j| {
            let l = self.lines[j];
            if container_head(l).is_some() {
                depth += 1;
            } else if l.marker() == ":::" {
                if depth == 0 {
                    return true;
                }
                depth -= 1;
            }
            false
        });
        let last = close.unwrap_or(self.lines.len() - 1);
        let lines: Vec<(Span, usize)> = self.lines[i..=last].iter().map(|l| (l.trimmed_span(), l.end())).collect();
        let inlines = inline::lines(self.src, &lines, &mut self.out);
        (Block { kind: BlockKind::Paragraph(inlines), span: line.start..self.lines[last].end() }, last + 1)
    }

    /// `@img("path", key=value, …) {#label}` from line `i` to the `)`
    /// closing it, or the end of the document: its arguments may take
    /// lines, blank ones too. An unclosed one is still a figure of its
    /// path, numbered while it is written; what follows isn't checked.
    fn figure(&mut self, i: usize) -> Option<(Block, usize)> {
        let line = self.lines[i];
        line_command(line.text).filter(|c| c.syntax == Syntax::Figure)?;
        let open = line.start + "@img".len();
        let opening = line.start..open + 1;
        let mark = self.out.mark();
        let parsed = crate::args::read(self.src, open, false, 0, &mut self.out);
        let args = parsed.groups.into_iter().flatten().chain(parsed.unclosed);
        let Some(end) = parsed.end else {
            // What it holds isn't checked: it runs to the end.
            self.out.forget_diagnostics(mark);
            self.out.scope(ScopeKind::Figure, opening.clone(), open + 1..self.src.len(), None);
            let d = Diagnostic::error(opening.clone(), "`@img(` isn't closed").help("end it with `)`");
            self.report(d);
            let path = args.take(1).filter(|a| a.key.is_none());
            let figure = crate::figures::figure(path.collect(), &opening, None, &mut Vec::new());
            let block = Block { kind: BlockKind::Figure(figure), span: line.start..self.src.len() };
            return Some((block, self.lines.len()));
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
            "chart" => self.delimited(
                i,
                "chart",
                ScopeKind::Chart,
                true,
                crate::charts::body,
                |opener, series, closed, out| {
                    BlockKind::Chart(crate::charts::chart(opener, series.unwrap_or_default(), closed, out))
                },
            ),
            "code" => self.delimited(
                i,
                "code",
                ScopeKind::CodeBlock,
                false,
                |b| b.rest(),
                |opener, code, _, out| crate::code::block(src, opener, code.unwrap_or(src.len()..src.len()), out),
            ),
            name => unreachable!("the command block `@{name}` has no type"),
        })
    }

    /// The command block `name` from line `i`, in a scope of `kind`:
    /// `@name(arguments)` (the arguments may take lines), then ` {#label}`
    /// if it is `labelled`, else nothing, on that line; the body's lines,
    /// as `body` reads them, and a line starting
    /// `@end(name)`, or the end of the document. `block` makes the block of
    /// them: of its opener, what its body read (`None` when none was), and
    /// whether it is closed, its diagnostics going to the `Vec` it is
    /// given.
    ///
    /// Arguments that aren't closed run to the end: only the first is
    /// kept, unchecked (what `block` finds wrong goes), and no body is
    /// read. A body
    /// that isn't closed runs to the end, read but not checked: its
    /// diagnostics go.
    fn delimited<T>(
        &mut self,
        i: usize,
        name: &'static str,
        kind: ScopeKind,
        labelled: bool,
        body: impl FnOnce(&mut Body<'_, '_>) -> T,
        block: impl FnOnce(Opener, Option<T>, bool, &mut Vec<Diagnostic>) -> BlockKind,
    ) -> (Block, usize) {
        let line = self.lines[i];
        let open = line.start + 1 + name.len();
        let opening = line.start..open + 1;
        let mark = self.out.mark();
        let parsed = crate::args::read(self.src, open, false, 0, &mut self.out);
        let Some(end) = parsed.end else {
            self.out.forget_diagnostics(mark);
            self.out.scope(ScopeKind::BlockArguments, open..open + 1, open + 1..self.src.len(), None);
            let d = Diagnostic::error(opening.clone(), format!("`@{name}(` isn't closed")).help("end it with `)`");
            self.report(d);
            // Its path only, as an image's: what follows it isn't checked,
            // nor referred to.
            let args = parsed.groups.into_iter().flatten().chain(parsed.unclosed).take(1).filter(|a| a.key.is_none());
            let args = args.collect();
            let kind = block(Opener { opening, args, label: None }, None, false, &mut Vec::new());
            return (Block { kind, span: line.start..self.src.len() }, self.lines.len());
        };
        self.out.scope(ScopeKind::BlockArguments, open..open + 1, open + 1..end - 1, Some(end - 1..end));
        let (label, last) = if labelled {
            let (label, _, last) = self.label_after(end, name);
            (label, last)
        } else {
            (None, self.alone_after(end, name))
        };
        let first = self.lines.get(last + 1).map_or(self.src.len() + 1, |l| l.start);
        let mark = self.out.mark();
        let mut reading = Body { src: self.src, name, next: first, out: &mut self.out, close: None };
        let content = body(&mut reading);
        let close = reading.close;
        let close_line = close.as_ref().map(|c| self.lines.partition_point(|l| l.start <= c.start) - 1);
        self.out.scope(kind, line.start..open, self.between(last, close_line), close.clone());
        if close.is_none() {
            self.out.forget_diagnostics(mark);
            let d = Diagnostic::error(line.start..open, format!("`@{name}(…)` isn't closed"))
                .help(format!("end it with `@end({name})` on a line of its own"));
            self.report(d);
        }
        let opener = Opener { opening, args: parsed.groups.into_iter().flatten().collect(), label };
        let mut diagnostics = Vec::new();
        let kind = block(opener, Some(content), close.is_some(), &mut diagnostics);
        diagnostics.into_iter().for_each(|d| self.report(d));
        let span = line.start..close.map_or(self.src.len(), |c| c.end);
        (Block { kind, span }, close_line.map_or(self.lines.len(), |c| c + 1))
    }

    /// `@source(id, key=value, …)` from line `i` to the `)` closing it, or
    /// the end of the document: its arguments may take lines, blank ones
    /// too.
    fn source(&mut self, i: usize) -> Option<(Block, usize)> {
        let line = self.lines[i];
        line_command(line.text).filter(|c| c.syntax == Syntax::Declaration)?;
        let open = line.start + "@source".len();
        let opening = line.start..open + 1;
        let mark = self.out.mark();
        let parsed = crate::args::read(self.src, open, false, 0, &mut self.out);
        let Some(end) = parsed.end else {
            // What it holds isn't checked: it runs to the end.
            self.out.forget_diagnostics(mark);
            self.out.scope(ScopeKind::Source, opening.clone(), open + 1..self.src.len(), None);
            let d = Diagnostic::error(opening.clone(), "`@source(` isn't closed").help("end it with `)`");
            self.report(d);
            let source = Source { id: String::new(), id_span: open + 1..open + 1, fields: Vec::new() };
            let block = Block { kind: BlockKind::Source(source), span: line.start..self.src.len() };
            return Some((block, self.lines.len()));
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

    /// Three or more backticks and the language, one word, to a line of as
    /// many backticks, or the end of the document.
    fn code_block(&mut self, i: usize) -> Option<(Block, usize)> {
        let open = self.lines[i];
        let n = fence(open.text)?;
        let mut lang = &open.marker()[n..];
        if lang.contains(|c: char| c == '`' || c.is_whitespace()) {
            let at = open.start + n..open.start + open.marker().len();
            let d = Diagnostic::error(at, "a code block's language is one word, right after the backticks");
            self.report(d.help("write ```` ```lang ````"));
            lang = "";
        }
        let close = (i + 1..self.lines.len())
            .find(|&j| self.lines[j].marker().len() == n && fence(self.lines[j].text) == Some(n));
        let content = self.between(i, close);
        let closer = close.map(|c| self.lines[c].start..self.lines[c].start + n);
        self.out.scope(ScopeKind::CodeBlock, open.start..open.start + n, content.clone(), closer);
        if close.is_none() {
            let fence = "`".repeat(n);
            self.report(
                Diagnostic::error(open.start..open.start + open.marker().len(), "this code block isn't closed")
                    .help(format!("end it with `{fence}` on a line of its own")),
            );
        }
        let code = self.src[content.clone()].to_owned();
        let kind = BlockKind::CodeBlock { lang: lang.to_owned(), code, code_span: content };
        let next = close.map_or(self.lines.len(), |c| c + 1);
        Some((Block { kind, span: open.start..self.end_of(close) }, next))
    }

    /// `$$` on a line, the formula's lines, and `$$` or `$$ {#label}`.
    fn math_block(&mut self, i: usize) -> Option<(Block, usize)> {
        let open = self.lines[i];
        if open.marker() != "$$" {
            return None;
        }
        // The first line starting with `$$` closes it; one with more than a
        // label after the `$$` is reported, as is a formula never closed,
        // which runs to the end of the document.
        let close = (i + 1..self.lines.len()).find(|&j| self.lines[j].text.starts_with("$$"));
        let content = self.between(i, close);
        let closer = close.map(|c| self.lines[c].start..self.lines[c].start + 2);
        self.out.scope(ScopeKind::MathBlock, open.start..open.start + 2, content.clone(), closer);
        let formula = crate::math::read(self.src, content.clone(), crate::math::Mode::Display, &mut self.out);
        let mut label = None;
        match close {
            Some(c) => {
                let l = self.lines[c];
                match lone_label(self.src, l.start + 2, l.start + l.marker().len()) {
                    Some(Some((name, span))) => {
                        self.out.labels.push(Label { name: name.clone(), span });
                        label = Some(name);
                    }
                    Some(None) => {}
                    None => {
                        let line = l.start..l.start + l.marker().len();
                        let d = Diagnostic::error(line, "after the closing `$$`, only a label may follow");
                        self.report(d.help("write `$$`, or `$$ {#label}`"));
                    }
                }
                for d in &formula.diagnostics {
                    let span = d.span.start + content.start..d.span.end + content.start;
                    self.report(Diagnostic { span, ..d.clone() });
                }
            }
            // What it holds isn't checked: its diagnostics go unreported.
            None => {
                let d = Diagnostic::error(open.start..open.start + 2, "this formula isn't closed")
                    .help("end it with `$$` on a line of its own");
                self.report(d);
            }
        }
        let math = self.src[content.clone()].to_owned();
        let kind = BlockKind::MathBlock { math, content, label, formula };
        let next = close.map_or(self.lines.len(), |c| c + 1);
        Some((Block { kind, span: open.start..self.end_of(close) }, next))
    }

    /// `::: kind Title {#label}` to the `:::` that closes it, or the end
    /// of the document; containers nest, [`MAX_NESTING`] deep.
    fn container(&mut self, i: usize) -> Option<(Block, usize)> {
        let line = self.lines[i];
        let (name, title_span) = container_head(line)?;
        if self.depth >= MAX_NESTING {
            return Some(self.too_deep(i));
        }
        let kind = ContainerKind::from_name(name);
        if kind.is_none() {
            let kinds: Vec<&str> = ContainerKind::ALL.iter().map(|k| k.name()).collect();
            let at = line.start + 4..line.start + 4 + name.len();
            let d = Diagnostic::error(at, format!("there is no `::: {name}` block"))
                .help(format!("the blocks are {}", kinds.join(", ")));
            self.report(d);
        }
        let (title, label) = self.labelled(title_span);
        self.depth += 1;
        let (blocks, next, close) = self.blocks(i + 1, true);
        self.depth -= 1;
        let content = self.between(i, close);
        let closer = close.map(|c| self.lines[c].start..self.lines[c].start + 3);
        self.out.scope(ScopeKind::Container, line.start..line.start + 3, content, closer);
        if close.is_none() {
            let head = line.start..line.start + line.marker().len();
            self.report(
                Diagnostic::error(head, format!("this `::: {name}` isn't closed"))
                    .help("end it with `:::` on a line of its own"),
            );
        }
        let kind = BlockKind::Container { kind, title, label, blocks };
        Some((Block { kind, span: line.start..self.end_of(close) }, next))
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
            .find(|&j| self.lines[j].is_blank() || interrupts(self.lines[j]))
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
            && !interrupts(line)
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
/// starts on one line.
fn interrupts(line: Line) -> bool {
    line.at_margin()
        && (fence(line.text).is_some()
            || line.marker() == "$$"
            || line.marker().starts_with(":::")
            || line_command(line.text).is_some()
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

/// `::: word`, then a space and the title: the word and the title's span.
fn container_head(line: Line<'_>) -> Option<(&str, Span)> {
    let rest = line.text.strip_prefix("::: ")?;
    let len = rest.find(char::is_whitespace).unwrap_or(rest.len());
    if len == 0 {
        return None;
    }
    Some((&rest[..len], line.skip(4 + len).trimmed_span()))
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

/// What is wrong with a `:::` line that opens no block and closes none.
fn stray_container(line: Line) -> Diagnostic {
    let span = line.start..line.start + line.marker().len();
    let rest = line.marker()[3..].trim_start();
    if rest.is_empty() {
        return Diagnostic::error(span, "this `:::` closes nothing")
            .help("remove it, or open a block above with `::: kind`");
    }
    let name: String = rest.chars().take_while(|c| !c.is_whitespace()).collect();
    Diagnostic::error(span, format!("`{}` opens no block", line.marker())).help(format!("write `::: {name}`"))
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

/// A command block's body, as its type's grammar reads it: line by line,
/// up to the line that closes the block, which only this recognizes.
pub(crate) struct Body<'a, 'o> {
    src: &'a str,
    /// The block's name, which its closer repeats: `@end(name)`.
    name: &'static str,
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
    /// its end: the line that closes it, or the end of the text.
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
        self.next = end + 1;
        Some(start..end)
    }

    /// Reads the body's lines to its end, taking them as written: the span
    /// they take, empty where the body ends when there are none.
    pub fn rest(&mut self) -> Span {
        let start = self.next.min(self.src.len());
        let mut end = start;
        while let Some(line) = self.line() {
            end = line.end;
        }
        start..end
    }

    /// Goes on from the line after the one `at` is on: what the grammar
    /// read there took lines, to `at`.
    pub fn resume_after(&mut self, at: usize) {
        self.next = self.src[at..].find('\n').map_or(self.src.len() + 1, |n| at + n + 1);
    }
}

/// The closer of the command block `name` that `line` is, if it is one:
/// `@end(name)` at its start, whose span this is. Anything after it on
/// the line, but spaces, is an error; it closes the block all the same.
fn closer(src: &str, line: Span, name: &str, out: &mut Out) -> Option<Span> {
    let rest = src[line.clone()].strip_prefix("@end(")?.strip_prefix(name)?.strip_prefix(')')?;
    let close = line.start..line.end - rest.len();
    let after = rest.trim();
    if !after.is_empty() {
        let at = close.end + rest.len() - rest.trim_start().len();
        let d = Diagnostic::error(at..at + after.len(), format!("nothing may follow `@end({name})` on its line"));
        out.report(d.help("put what follows on a line of its own"));
    }
    Some(close)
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
    fn code_blocks() {
        let src = "```rust\nfn a() {}\n\n  b\n````\n```\nafter\n```\nopen";
        let b = blocks(src);
        let BlockKind::CodeBlock { lang, code, code_span } = &b[0].kind else { panic!() };
        assert_eq!((lang.as_str(), code.as_str()), ("rust", "fn a() {}\n\n  b\n````"));
        assert_eq!(&src[code_span.clone()], "fn a() {}\n\n  b\n````");
        assert_eq!(&src[b[0].span.clone()], "```rust\nfn a() {}\n\n  b\n````\n```");
        let BlockKind::CodeBlock { code, .. } = &b[2].kind else { panic!() };
        assert_eq!(code, "open");
        // Without lines, its code is empty at the end of the document, or
        // at the start of its closing line.
        let BlockKind::CodeBlock { code, code_span, .. } = &blocks("```")[0].kind else { panic!() };
        assert_eq!((code.as_str(), code_span.clone()), ("", 3..3));
        let BlockKind::CodeBlock { code_span, .. } = &blocks("```\n```")[0].kind else { panic!() };
        assert_eq!(code_span.clone(), 4..4);
        assert_eq!(kinds("~~~\nx\n~~~\n\n ```\nx"), ["p", "p"]);
        // Backticks open a code block whatever follows them.
        assert_eq!(kinds("``` rust\nx\n```"), ["code"]);
        assert_eq!(
            errors("``` rust\nx\n```"),
            [(" rust", "a code block's language is one word, right after the backticks".into())]
        );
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
        let src = "@img(\"a.png\") {#a}\n\n::: note\n@img(\"b.png\",\n  caption=\"B\")\n:::\n\nText\n@img(\"c.png\")";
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
            ("@img(\"a.png\", caption=@format(See @ref(x)))", &[("@ref(x)", "a caption refers to nothing")]),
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
        // A caption, of one left open, refers to nothing yet, first or not.
        for src in
            ["@img(\"a.png\", caption=@format(See @ref(nothing)),\n", "@img(caption=@format(See @ref(nothing)),\n"]
        {
            let found: Vec<String> = crate::analyze(src).diagnostics().iter().map(|d| d.message.clone()).collect();
            assert_eq!(found, ["`@img(` isn't closed"], "{src}");
        }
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
    fn containers() {
        let src = "::: theorem Pythagoras {#thm-p}\n$a^2 + b^2 = c^2$\n\n::: proof\nTrivial.\n:::\n:::\nafter";
        let b = blocks(src);
        let BlockKind::Container { kind, title, label, blocks: inner } = &b[0].kind else { panic!() };
        assert_eq!(
            (*kind, text(title).as_str(), label.as_deref()),
            (Some(ContainerKind::Theorem), "Pythagoras", Some("thm-p"))
        );
        assert!(
            matches!(&inner[1].kind, BlockKind::Container { kind: Some(ContainerKind::Proof), title, .. } if title.is_empty())
        );
        assert_eq!(&src[b[0].span.clone()], &src[..src.len() - 6]);
        assert!(matches!(b[1].kind, BlockKind::Paragraph(_)));
    }

    #[test]
    fn containers_are_strict() {
        let b = blocks("text\n::: tip\nopen");
        assert!(
            matches!(&b[1].kind, BlockKind::Container { kind: Some(ContainerKind::Tip), blocks, .. } if blocks.len() == 1)
        );
        assert_eq!(b[1].span.end, 17);
        // `::: word` opens a container whatever the word: one that names
        // no kind is an error. `:::word` opens none.
        assert_eq!(kinds("::: nope\nx\n:::"), ["box"]);
        assert!(matches!(&blocks("::: nope\nx\n:::")[0].kind, BlockKind::Container { kind: None, .. }));
        assert!(matches!(
            &blocks("::: Note\nx\n:::")[0].kind,
            BlockKind::Container { kind: Some(ContainerKind::Note), .. }
        ));
        assert_eq!(kinds(":::note\nx"), ["p"]);
        assert_eq!(kinds("::: notes\nx\n:::"), ["box"]);
        // A container holds what opens in it till it closes.
        assert_eq!(kinds("::: note\n@code()\n:::\nx"), ["box"]);
        let errors = |src: &str| -> Vec<String> {
            parse(src).2.into_iter().map(|d| format!("{}: {}", &src[d.span.clone()], d)).collect()
        };
        assert_eq!(
            errors("::: nope\nx\n:::"),
            [format!(
                "nope: there is no `::: nope` block; the blocks are {}",
                ContainerKind::ALL.map(|k| k.name()).join(", ")
            ),]
        );
        assert_eq!(errors(":::note\nx"), [":::note: `:::note` opens no block; write `::: note`"]);
        assert_eq!(errors(":::"), [":::: this `:::` closes nothing; remove it, or open a block above with `::: kind`"]);
        assert_eq!(
            errors("::: tip\nopen"),
            ["::: tip: this `::: tip` isn't closed; end it with `:::` on a line of its own"]
        );
    }

    #[test]
    fn unclosed_code_and_math_are_errors() {
        let errors = |src: &str| -> Vec<String> {
            parse(src).2.into_iter().map(|d| format!("{}: {}", &src[d.span.clone()], d.message)).collect()
        };
        assert_eq!(errors("````rust\nfn x\n```"), ["````rust: this code block isn't closed"]);
        assert_eq!(errors("```\nx\n```"), Vec::<String>::new());
        assert_eq!(errors("@code(rust)\nfn x"), ["@code: `@code(…)` isn't closed"]);
        assert_eq!(errors("@code()\nx\n@end(code)"), Vec::<String>::new());
        assert_eq!(errors("$$\nx^2"), ["$$: this formula isn't closed"]);
        assert_eq!(errors("$$\nx\n$$ junk"), ["$$ junk: after the closing `$$`, only a label may follow"]);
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
        assert_eq!(kinds(" - a\n\n > q\n\n ---\n\n ::: note\n x"), ["p", "p", "p", "p"]);
        assert_eq!(kinds("\t# tab"), ["p"]);
    }

    /// How many containers deep `blocks` nest, and the text of the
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
        format!("{}x\n{}", "::: note\n".repeat(n), ":::\n".repeat(n))
    }

    #[test]
    fn containers_nest_at_most_max_nesting_deep() {
        let too_deep = format!("containers nest at most {MAX_NESTING} deep");
        for n in [MAX_NESTING - 1, MAX_NESTING] {
            let src = nested(n);
            assert_eq!(depth(&blocks(&src)).0, n, "{n}");
            assert_eq!(errors(&src), [], "{n}");
        }
        // What is too deep is read as text, markers and all, to its `:::`.
        let src = nested(MAX_NESTING + 1);
        let (doc, _, diagnostics) = parse(&src);
        assert_eq!(depth(&doc.blocks), (MAX_NESTING, "::: note x :::".to_owned()));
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
        let src = "# A {#sec-a}\n\n::: theorem T {#thm}\n$$\nx\n$$ {#eq}\n:::\n\n| h |\n|---|\n| 1 |\n: Cap {#tbl}\n\n\
                   @img(\"x.png\", caption=\"{#no}\") {#fig}\n\n::: note\n@img(\"y.png\",\n  width=\"5cm\") {#boxed}\n:::";
        let found = labels(src);
        let names: Vec<&str> = found.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["sec-a", "thm", "eq", "tbl", "fig", "boxed"]);
        assert_eq!(found[0].1, "{#sec-a}");
        assert_eq!(found[2].1, "{#eq}");
        assert_eq!(found[4].1, "{#fig}");
    }

    #[test]
    fn a_malformed_label_is_an_error() {
        let src = "# Title {#a b}\n\n::: note N {#}\nx\n:::\n\n| h |\n|---|\n| 1 |\n: Cap {#c!}\n\n# Fine {#ok}";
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
        let src = "::: note\n$$\na = b\n+ @nope\n$$\n:::";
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
            [
                ("$", "this `$` opens a formula that isn't closed on its line"),
                ("$$", "display math is `$$` on a line of its own"),
            ]
        );
    }

    #[test]
    fn what_a_formula_left_open_holds_isnt_checked() {
        assert_eq!(diags("$$\n(x\n"), [(crate::Severity::Error, "$$")]);
        assert_eq!(diags("a $(x"), [(crate::Severity::Error, "$")]);
    }

    #[test]
    fn each_formula_carries_its_parse() {
        use crate::ast::{BlockKind, InlineKind, each_block, each_inline};
        use crate::math::{self, Mode};
        let a = crate::analyze("a $x^2$ b\n\n$$\n(a\n+ b\n$$");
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
