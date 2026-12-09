//! Where a caret is, in Rin's terms: the place to complete and the token
//! there. The tree says whether the caret is in code or a formula; a scan
//! back over the caret's line, the `@source` or `@img` block it is in, finds the
//! token, by rinc's rules, and rinc's argument parser, run on the text up
//! to the token, says where in a command's arguments it is.

use std::ops::Range;

use rinc::Analysis;
use rinc::args::{self, Parsed};
use rinc::ast::{Arg, Block, BlockKind, InlineKind, Value, ValueKind, each_block, each_inline};
use rinc::commands::{self, Command, Place, Syntax};
use rinc::inline::is_label_byte;
use rinc::sources::FieldKind;

use crate::offer::{field_kind, takes_names};

/// A place to complete, and its token.
pub(crate) struct Found {
    pub slot: Slot,
    /// The whole token around the caret.
    pub range: Range<usize>,
    /// The token's start to the caret.
    pub typed: Range<usize>,
}

/// What may be written at a place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Slot {
    /// A command in text; at a line's start, those that are a block of
    /// their own too (`@source` only where sources are declared: before
    /// any other block).
    Commands { line: bool, sources: bool },
    /// A name in a formula.
    Math,
    /// `@ref(…)`'s label.
    Label,
    /// A source `@cite(…)` names, first in each of its groups.
    Source,
    /// A citation's locators, but those `used` in its group.
    Locator(Vec<String>),
    /// A source's fields, but those `used`.
    Field(Vec<String>),
    /// An image's keys, but those `used`.
    FigureKey(Vec<String>),
    /// A source's `type`.
    Type,
    /// An item of a list of names: `@person(…)` or `@org(…)`.
    NameCall,
    /// A text field's `@format(…)`.
    Format,
    /// A person's names, but those `used`.
    PersonKey(Vec<String>),
    /// A heading, after `](#`.
    Anchor,
    /// A place in Rin where nothing may be completed.
    Nothing,
}

/// The place to complete at `caret`, if it is one in Rin.
pub(crate) fn at(a: &Analysis, caret: usize) -> Option<Found> {
    let text = a.text();
    let doc = a.document();
    let within = |span: &Range<usize>| {
        span.start < caret && (caret < span.end || (caret == span.end && !text[..caret].ends_with('\n')))
    };
    // The front matter and code are taken as written.
    if doc.front_matter.as_ref().is_some_and(|f| within(&f.span)) {
        return None;
    }
    let block = block_at(&doc.blocks, caret);
    let Literal { code, math, destination } = literal_at(text, block, caret, &within);
    if code {
        return None;
    }
    if math || unclosed_formula(a, caret) {
        let start = caret - text[..caret].bytes().rev().take_while(u8::is_ascii_alphabetic).count();
        if start == 0 || text.as_bytes()[start - 1] != b'@' {
            return None;
        }
        let end = caret + text[caret..].bytes().take_while(u8::is_ascii_alphabetic).count();
        return Some(Found { slot: Slot::Math, range: start - 1..end, typed: start - 1..caret });
    }
    let ls = text[..caret].rfind('\n').map_or(0, |i| i + 1);
    let figure = figure_open(text, &doc.blocks, caret);
    // An image's path names a file: the editor's to complete.
    if figure.is_some_and(|open| image_path(text, open, caret)) {
        return None;
    }
    // A token of a command's arguments: label characters, or a call's
    // `@name`.
    let word = caret - text[..caret].bytes().rev().take_while(|&c| is_label_byte(c)).count();
    let call = word > 0 && text.as_bytes()[word - 1] == b'@';
    let start = if call { word - 1 } else { word };
    let end = caret + text[caret..].bytes().take_while(|&c| is_label_byte(c)).count();
    if let Some(slot) = in_arguments(text, &code_spans(block), ls, figure, start, call).filter(|_| !destination) {
        return Some(Found { slot, range: start..end, typed: start..caret });
    }
    // A heading's name, after `](#`.
    let name = caret - text[..caret].bytes().rev().take_while(|c| !b" \t\n()[]#".contains(c)).count();
    if text[..name].ends_with("](#") {
        let end = caret + text[caret..].bytes().take_while(|c| !b" \t\n()[]#".contains(c)).count();
        return Some(Found { slot: Slot::Anchor, range: name..end, typed: name..caret });
    }
    // A link's destination is an address: a heading's name goes there,
    // never a command.
    if destination {
        return None;
    }
    // A command, where a word starts, as the parser reads one.
    let name = caret - text[..caret].bytes().rev().take_while(u8::is_ascii_alphanumeric).count();
    let at = name.checked_sub(1).filter(|&at| text.as_bytes()[at] == b'@')?;
    let before = text[..at].chars().next_back();
    if before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '\\') {
        return None;
    }
    let end = caret + text[caret..].bytes().take_while(u8::is_ascii_alphanumeric).count();
    let le = text[end..].find('\n').map_or(text.len(), |i| end + i);
    let rest = text[end..le].trim();
    let line = at == ls && (rest.is_empty() || rest.starts_with('('));
    // Sources are declared before any other block: every block begun
    // before this line, the paragraph this line may continue included, is
    // one.
    let sources = doc.blocks.iter().take_while(|b| b.span.start < ls).all(|b| matches!(b.kind, BlockKind::Source(_)));
    Some(Found { slot: Slot::Commands { line, sources }, range: at..end, typed: at..caret })
}

/// The top-level block `caret` is in or ends.
fn block_at(blocks: &[Block], caret: usize) -> Option<&Block> {
    let i = blocks.partition_point(|b| b.span.start < caret);
    i.checked_sub(1).map(|i| &blocks[i]).filter(|b| caret <= b.span.end)
}

/// What, taken as written, a caret is in.
#[derive(Default)]
struct Literal {
    code: bool,
    math: bool,
    /// A link's destination.
    destination: bool,
}

/// What, taken as written, `caret` is in, in `block`.
fn literal_at(text: &str, block: Option<&Block>, caret: usize, within: &impl Fn(&Range<usize>) -> bool) -> Literal {
    let Some(block) = block else { return Literal::default() };
    let blocks = std::slice::from_ref(block);
    let (mut code, mut math, mut destination) = (false, false, false);
    each_block(blocks, &mut |b| match &b.kind {
        BlockKind::CodeBlock { .. } => code |= within(&b.span),
        BlockKind::MathBlock { lines, .. } => math |= lines.iter().any(|l| l.start <= caret && caret <= l.end),
        _ => {}
    });
    let inside = |span: &Range<usize>| span.start < caret && caret < span.end;
    each_inline(blocks, &mut |i| match &i.kind {
        InlineKind::Code { .. } => code |= inside(&i.span),
        InlineKind::Math { .. } => math |= inside(&i.span),
        // From the `](` after the text to the closing `)`.
        InlineKind::Link { children, .. } => {
            let from = children.last().map_or(i.span.start, |c| c.span.end);
            destination |= text[from..i.span.end].find("](").is_some_and(|k| inside(&(from + k + 1..i.span.end)));
        }
        _ => {}
    });
    Literal { code, math, destination }
}

/// The inline code in `block`: what a command there is only written in.
fn code_spans(block: Option<&Block>) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    each_inline(block.map(std::slice::from_ref).unwrap_or_default(), &mut |i| {
        if let InlineKind::Code { .. } = i.kind {
            spans.push(i.span.clone());
        }
    });
    spans
}

/// Whether a `$` before `caret` on its line opens a formula that isn't
/// closed: where rinc reports one.
fn unclosed_formula(a: &Analysis, caret: usize) -> bool {
    let text = a.text();
    let ls = text[..caret].rfind('\n').map_or(0, |i| i + 1);
    a.diagnostics().iter().any(|d| d.is_error() && (ls..caret).contains(&d.span.start) && &text[d.span.clone()] == "$")
}

/// The place in a command's arguments the token at `start` (a call's
/// `@name` if `call`) is, if the caret is in the arguments of a source
/// declared on lines up to here, of the image whose `(` is at `figure`, or
/// of a command in text on this line, outside the inline `code`.
fn in_arguments(
    text: &str,
    code: &[Range<usize>],
    ls: usize,
    figure: Option<usize>,
    start: usize,
    call: bool,
) -> Option<Slot> {
    let image = figure.and_then(|open| Some((commands::command("img")?, open)));
    [source_open(text, ls), image, text_command(text, code, ls, start)]
        .into_iter()
        .flatten()
        .find_map(|(command, open)| arguments_slot(text, command, open, start, call))
}

/// The place in the arguments of `command`, whose `(` is at `open`, the
/// token at `start` is, if they are open there.
fn arguments_slot(text: &str, command: &Command, open: usize, start: usize, call: bool) -> Option<Slot> {
    if open >= start {
        return None;
    }
    let prefix = &text[..start];
    if command.syntax == Syntax::Label {
        // `@ref(` and the label: nothing comes between.
        if text[open..start].contains(')') {
            return None;
        }
        return Some(if start == open + 1 && !call { Slot::Label } else { Slot::Nothing });
    }
    let parsed = args::parse(prefix, open, command.syntax == Syntax::Citations);
    if parsed.end.is_some() {
        return None;
    }
    if in_string(text, open, start) {
        return Some(Slot::Nothing);
    }
    Some(slot(&parsed, prefix, command, call))
}

/// Whether `start` is inside a string of the arguments from `open`.
fn in_string(text: &str, open: usize, start: usize) -> bool {
    string_start(text, open, start).is_some()
}

/// Where the string of the arguments from `open` that `start` is inside
/// opens, if it is in one. A string is on one line, and `\"` and `\\` in it
/// write a quote and a backslash: the quotes before `start` on its line
/// pair up, or one is open.
fn string_start(text: &str, open: usize, start: usize) -> Option<usize> {
    let from = text[..start].rfind('\n').map_or(0, |i| i + 1).max(open + 1);
    args::open_string(&text[from..start]).map(|i| from + i)
}

/// Whether `caret` is in an image's path: the string right after the `(`
/// of its `@img(`, at `open`, past spaces and a quote's `>`.
fn image_path(text: &str, open: usize, caret: usize) -> bool {
    string_start(text, open, caret).is_some_and(|q| blank(&text[open + 1..q]))
}

/// Whether `s` holds nothing but spaces, line breaks and a quote's `>`.
fn blank(s: &str) -> bool {
    s.chars().all(|c| c.is_whitespace() || c == '>')
}

/// The `(` of the image whose `@img(…)` holds `caret`, in `blocks`, at
/// any depth: in a list, a quote or a callout too. The line after its
/// last, blank so far, is one its arguments may go on to.
fn figure_open(text: &str, blocks: &[Block], caret: usize) -> Option<usize> {
    let top = blocks.partition_point(|b| b.span.start < caret).checked_sub(1)?;
    let mut open = None;
    each_block(std::slice::from_ref(&blocks[top]), &mut |b| {
        let after = text.get(b.span.end..caret).filter(|a| a.matches('\n').count() <= 1 && blank(a));
        if matches!(b.kind, BlockKind::Figure(_)) && b.span.start < caret && (caret <= b.span.end || after.is_some()) {
            open = Some(b.span.start + "@img".len());
        }
    });
    open
}

/// The `@source(` whose block holds the line at `ls`, and its `(`: its
/// lines are those up to here, none blank.
fn source_open(text: &str, ls: usize) -> Option<(&'static Command, usize)> {
    let mut l = ls;
    loop {
        let line = &text[l..text[l..].find('\n').map_or(text.len(), |i| l + i)];
        // A blank line ends a source: one above the caret's own.
        if l < ls && line.trim().is_empty() {
            return None;
        }
        if let Some(c) = commands::line_command(line).filter(|c| c.syntax == Syntax::Declaration) {
            return Some((c, l + 1 + c.name.len()));
        }
        l = text[..l.checked_sub(1)?].rfind('\n').map_or(0, |i| i + 1);
    }
}

/// The last command in text with arguments before `start` on the line at
/// `ls`: `@ref(` or `@cite(`, where a word starts, not in `code`, and not
/// in the arguments of the one before it.
fn text_command(text: &str, code: &[Range<usize>], ls: usize, start: usize) -> Option<(&'static Command, usize)> {
    let b = text.as_bytes();
    // The command found so far, its `(`, and the end of its arguments if
    // they close before `start`.
    let mut found: Option<(&'static Command, usize, Option<usize>)> = None;
    for (k, _) in text[ls..start].match_indices('@') {
        let at = ls + k;
        let before = text[..at].chars().next_back();
        if before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '\\') || code.iter().any(|c| c.contains(&at))
        {
            continue;
        }
        let in_found = found.is_some_and(|(c, open, end)| match end {
            Some(end) => at < end,
            None => c.syntax != Syntax::Label && in_string(text, open, at),
        });
        if in_found {
            continue;
        }
        let open = at + 1 + b[at + 1..].iter().take_while(|c| c.is_ascii_alphanumeric()).count();
        let command = commands::command(&text[at + 1..open]).filter(|c| c.place == Place::Text);
        if let Some(c) = command.filter(|_| b.get(open) == Some(&b'(') && open < start) {
            found = Some((c, open, arguments_end(text, c, open, start)));
        }
    }
    found.map(|(c, open, _)| (c, open))
}

/// Just past the `)` that closes the arguments of `command` from the `(`
/// at `open`, if one does before `start`.
fn arguments_end(text: &str, command: &Command, open: usize, start: usize) -> Option<usize> {
    if command.syntax == Syntax::Label {
        return text[open..start].find(')').map(|i| open + i + 1);
    }
    args::parse(&text[..start], open, command.syntax == Syntax::Citations).end
}

/// Where in `command`'s arguments, parsed up to the token (`prefix`), the
/// token is.
fn slot(parsed: &Parsed, prefix: &str, command: &Command, call: bool) -> Slot {
    let len = prefix.len();
    // The parser came to the end of the text where a value or key goes;
    // not inside a string, or after a complete value.
    if !parsed.diagnostics.iter().any(|d| d.span == (len..len)) {
        return Slot::Nothing;
    }
    let before = prefix.trim_end_matches([' ', '\t', '\n']);
    let last = before.as_bytes().last().copied();
    let key_before = || {
        let k = &before[..before.len() - 1];
        k[k.len() - k.bytes().rev().take_while(|&c| is_label_byte(c)).count()..].to_owned()
    };
    let used = |args: &[Arg]| args.iter().filter_map(|a| a.key.clone()).collect::<Vec<_>>();
    let only = |slot: Slot, wanted: bool| if call == wanted { slot } else { Slot::Nothing };
    match innermost(parsed.unclosed.as_ref(), len) {
        Inner::List(key) => match last {
            Some(b'[' | b',') if key.as_deref().is_some_and(takes_names) => Slot::NameCall,
            _ => Slot::Nothing,
        },
        Inner::Call("person", args) => match last {
            Some(b'(' | b',') => only(Slot::PersonKey(used(args)), false),
            _ => Slot::Nothing,
        },
        Inner::Call(..) => Slot::Nothing,
        Inner::Top => match (command.syntax, last) {
            (Syntax::Citations, Some(b'(' | b';')) => only(Slot::Source, false),
            (Syntax::Citations, Some(b',')) => {
                only(Slot::Locator(used(parsed.groups.last().map_or(&[], Vec::as_slice))), false)
            }
            (Syntax::Declaration, Some(b',')) => {
                let args: Vec<Arg> = parsed.groups.iter().flatten().cloned().collect();
                only(Slot::Field(used(&args)), false)
            }
            (Syntax::Declaration, Some(b'=')) => match field_kind(&key_before()) {
                Some(FieldKind::Type) => only(Slot::Type, false),
                Some(FieldKind::Text) => Slot::Format,
                _ => Slot::Nothing,
            },
            (Syntax::Figure, Some(b',')) => {
                let args: Vec<Arg> = parsed.groups.iter().flatten().cloned().collect();
                only(Slot::FigureKey(used(&args)), false)
            }
            (Syntax::Figure, Some(b'=')) if key_before() == "caption" => Slot::Format,
            _ => Slot::Nothing,
        },
    }
}

/// The list or call the arguments' text ends in.
enum Inner<'a> {
    /// The command's own arguments.
    Top,
    /// A list, the value of `key`.
    List(Option<String>),
    /// A call: its name and its arguments so far.
    Call(&'a str, &'a [Arg]),
}

/// The innermost list or call that `unclosed` (the argument the text, of
/// length `len`, ends in) holds open. What is open runs to the end.
fn innermost(unclosed: Option<&Arg>, len: usize) -> Inner<'_> {
    let Some(arg) = unclosed else { return Inner::Top };
    let mut key = arg.key.clone();
    let mut value: &Value = &arg.value;
    loop {
        let open = |v: &Value| v.span.end == len && matches!(v.kind, ValueKind::List(_) | ValueKind::Call { .. });
        match &value.kind {
            ValueKind::List(items) => match items.last().filter(|v| open(v)) {
                Some(v) => value = v,
                None => return Inner::List(key),
            },
            ValueKind::Call { name, args } => match args.last().filter(|a| open(&a.value)) {
                Some(a) => {
                    key = a.key.clone();
                    value = &a.value;
                }
                None => return Inner::Call(name, args),
            },
            _ => return Inner::Top,
        }
    }
}
