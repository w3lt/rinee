//! Where a caret is, in Rin's terms: the place to complete and the token
//! there. rinc's scope at the caret says which grammar reads it: text,
//! code, a formula, a command's arguments. In arguments, rinc's argument
//! parser, run on the text up to the token, says where the token is.

use std::ops::Range;

use rinc::Analysis;
use rinc::args::{self, Parsed};
use rinc::ast::{Arg, BlockKind, SeriesKind, Value, ValueKind, each_block};
use rinc::commands::{self, Command, Syntax};
use rinc::inline::is_label_byte;
use rinc::scope::{ScopeId, ScopeKind};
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
    /// any other block), and in a command block holding blocks, its
    /// `@end(…)` and, first in it, its own commands.
    Commands { line: bool, sources: bool, within: Option<Within> },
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
    /// A source's `type`.
    Type,
    /// An item of a list of names: `@person(…)` or `@org(…)`.
    NameCall,
    /// A text field's `@format(…)`.
    Format,
    /// A person's names, but those `used`.
    PersonKey(Vec<String>),
    /// A command's keys, of `keys`, but those `used`: an image's, a
    /// chart's, a series'.
    Keys(&'static [(&'static str, &'static str)], Vec<String>),
    /// A line of the body of the command block named: what it holds, and
    /// its `@end(…)`.
    Body(&'static str),
    /// A heading, after `](#`.
    Anchor,
    /// A place in Rin where nothing may be completed.
    Nothing,
}

/// The command block holding blocks that a line is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Within {
    pub name: &'static str,
    /// Whether nothing but blank lines comes before the line in it: its
    /// own commands, such as `@title(…)`, go there only.
    pub first: bool,
}

/// The place to complete at `caret`, if it is one in Rin.
pub(crate) fn at(a: &Analysis, caret: usize) -> Option<Found> {
    let text = a.text();
    let scopes = a.scopes();
    let id = a.scope_at(caret);
    // A token of a command's arguments: label characters, or a call's
    // `@name`.
    let word = caret - text[..caret].bytes().rev().take_while(|&c| is_label_byte(c)).count();
    let call = word > 0 && text.as_bytes()[word - 1] == b'@';
    let start = if call { word - 1 } else { word };
    let end = caret + text[caret..].bytes().take_while(|&c| is_label_byte(c)).count();
    let token = |slot| Some(Found { slot, range: start..end, typed: start..caret });
    match scopes[id].kind {
        // Taken as written.
        ScopeKind::FrontMatter | ScopeKind::CodeBlock | ScopeKind::Code | ScopeKind::MathText => None,
        ScopeKind::Math
        | ScopeKind::MathBlock
        | ScopeKind::MathBrackets
        | ScopeKind::MathGroup
        | ScopeKind::MathArguments => math_name(text, caret),
        ScopeKind::Destination | ScopeKind::Autolink => anchor(text, caret),
        ScopeKind::Reference => {
            let open = scopes[id].open.end;
            token(if start == open && !call { Slot::Label } else { Slot::Nothing })
        }
        ScopeKind::References => token(Slot::Nothing),
        // An image's, a chart's or a table's path: a path, which the
        // editor completes.
        ScopeKind::String if file_path(a, id) => None,
        // A code block's language: a name, which the editor completes, as
        // it knows the languages it highlights.
        ScopeKind::BlockArguments if command_of(a, id).is_some_and(|(c, _)| c.syntax == Syntax::Language) => None,
        // A string of a command's arguments; a link's title.
        ScopeKind::String => command_of(a, id).and_then(|_| token(Slot::Nothing)),
        ScopeKind::Source
        | ScopeKind::Figure
        | ScopeKind::BlockArguments
        | ScopeKind::Series
        | ScopeKind::Citation
        | ScopeKind::List
        | ScopeKind::Call => {
            let (command, open) = command_of(a, id)?;
            token(arguments_slot(text, command, open, start, call))
        }
        // A plot's functions: formulas, and its closer at a line's start.
        ScopeKind::Plot => {
            let block = block_name(a, id)?;
            match text_slot(a, caret) {
                Some(found @ Found { slot: Slot::Commands { line: true, .. }, .. }) => {
                    Some(Found { slot: Slot::Body(block), ..found })
                }
                _ => math_name(text, caret),
            }
        }
        // A command block's body: a command at a line's start.
        ScopeKind::Chart | ScopeKind::Table => {
            let block = block_name(a, id)?;
            text_slot(a, caret).map(|found| match found.slot {
                Slot::Commands { line: true, .. } => Found { slot: Slot::Body(block), ..found },
                _ => Found { slot: Slot::Nothing, ..found },
            })
        }
        // A callout's blocks: at a line's start, its closer and, first in
        // it, its own commands too.
        ScopeKind::Container => {
            let name = block_name(a, id)?;
            text_slot(a, caret).map(|found| match found.slot {
                Slot::Commands { line: true, sources, .. } => {
                    let first = first_in(a, scopes[id].open.start, found.range.start);
                    let within = Some(Within { name, first });
                    Found { slot: Slot::Commands { line: true, sources, within }, ..found }
                }
                _ => found,
            })
        }
        // A row's cells: text, with no block at a line's start.
        ScopeKind::Row => text_slot(a, caret).map(|found| match found.slot {
            Slot::Commands { sources, .. } => {
                Found { slot: Slot::Commands { line: false, sources, within: None }, ..found }
            }
            _ => found,
        }),
        // Text: the document's, a container's, a style's, a link's, or a
        // `@format(…)`'s. A source's refers to nothing: no `@ref` or `@cite`.
        _ => text_slot(a, caret).map(|found| match found.slot {
            Slot::Commands { .. } if in_source(a, id) => Found { slot: Slot::Nothing, ..found },
            _ => found,
        }),
    }
}

/// Whether nothing but blank lines comes before the line starting at `ls`
/// in the callout starting at `at`: neither its title nor a block. What
/// starts on that line is what is being written.
fn first_in(a: &Analysis, at: usize, ls: usize) -> bool {
    let mut first = true;
    each_block(&a.document().blocks, &mut |b| {
        if let BlockKind::Container { title, blocks, .. } = &b.kind
            && b.span.start == at
        {
            first = title.as_ref().is_none_or(|t| t.span.start >= ls) && blocks.iter().all(|b| b.span.start >= ls);
        }
    });
    first
}

/// The name of the command block whose body is scope `id`: its opener is
/// `@name`.
fn block_name(a: &Analysis, id: ScopeId) -> Option<&'static str> {
    let opener = a.text().get(a.scopes()[id].open.clone())?;
    Some(commands::command(opener.strip_prefix('@')?)?.name)
}

/// Whether scope `id` is in a `@source(…)`, at any depth.
fn in_source(a: &Analysis, id: ScopeId) -> bool {
    let scopes = a.scopes();
    std::iter::successors(Some(id), |&id| scopes[id].parent).any(|id| scopes[id].kind == ScopeKind::Source)
}

/// The command whose arguments hold scope `id`, and its `(`: a citation's,
/// a source's, an image's, a chart's or a series'.
fn command_of(a: &Analysis, mut id: ScopeId) -> Option<(&'static Command, usize)> {
    let scopes = a.scopes();
    loop {
        let s = &scopes[id];
        match s.kind {
            ScopeKind::Citation
            | ScopeKind::Source
            | ScopeKind::Figure
            | ScopeKind::BlockArguments
            | ScopeKind::Series => {
                // `@name(`, as the parser writes it, the scope opening at
                // its `@` or, a command block's, at its `(`; a decoded
                // table may say otherwise.
                let open = s.open.end.checked_sub(1)?;
                let before = a.text().get(..open).filter(|_| a.text().get(open..s.open.end) == Some("("))?;
                let name = &before[before.rfind('@')? + 1..];
                return Some((commands::command(name)?, open));
            }
            ScopeKind::String | ScopeKind::List | ScopeKind::Call => id = s.parent?,
            _ => return None,
        }
    }
}

/// Whether string `id` is an image's, a chart's or a table's path: the
/// first of its arguments.
fn file_path(a: &Analysis, id: ScopeId) -> bool {
    let s = &a.scopes()[id];
    let Some(command) =
        s.parent.map(|p| &a.scopes()[p]).filter(|p| matches!(p.kind, ScopeKind::Figure | ScopeKind::BlockArguments))
    else {
        return false;
    };
    let takes_path =
        command_of(a, id).is_some_and(|(c, _)| matches!(c.syntax, Syntax::Figure | Syntax::Chart | Syntax::Table));
    takes_path && a.text()[command.content.start..s.open.start].trim().is_empty()
}

/// A name in a formula: `@` and letters.
fn math_name(text: &str, caret: usize) -> Option<Found> {
    let start = caret - text[..caret].bytes().rev().take_while(u8::is_ascii_alphabetic).count();
    if start == 0 || text.as_bytes()[start - 1] != b'@' {
        return None;
    }
    let end = caret + text[caret..].bytes().take_while(u8::is_ascii_alphabetic).count();
    Some(Found { slot: Slot::Math, range: start - 1..end, typed: start - 1..caret })
}

/// A heading's name, after `](#`.
fn anchor(text: &str, caret: usize) -> Option<Found> {
    let name = caret - text[..caret].bytes().rev().take_while(|c| !b" \t\n()[]#".contains(c)).count();
    if !text[..name].ends_with("](#") {
        return None;
    }
    let end = caret + text[caret..].bytes().take_while(|c| !b" \t\n()[]#".contains(c)).count();
    Some(Found { slot: Slot::Anchor, range: name..end, typed: name..caret })
}

/// The place to complete at `caret` in text: a heading's name after `](#`,
/// or a command where a word starts, as the parser reads one.
fn text_slot(a: &Analysis, caret: usize) -> Option<Found> {
    let text = a.text();
    if let Some(found) = anchor(text, caret) {
        return Some(found);
    }
    let name = caret - text[..caret].bytes().rev().take_while(u8::is_ascii_alphanumeric).count();
    let at = name.checked_sub(1).filter(|&at| text.as_bytes()[at] == b'@')?;
    let before = text[..at].chars().next_back();
    if before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '\\') {
        return None;
    }
    let end = caret + text[caret..].bytes().take_while(u8::is_ascii_alphanumeric).count();
    let ls = text[..caret].rfind('\n').map_or(0, |i| i + 1);
    let le = text[end..].find('\n').map_or(text.len(), |i| end + i);
    let rest = text[end..le].trim();
    let line = at == ls && (rest.is_empty() || rest.starts_with('('));
    // Sources are declared before any other block: every block begun
    // before this line, the paragraph this line may continue included, is
    // one.
    let blocks = &a.document().blocks;
    let sources = blocks.iter().take_while(|b| b.span.start < ls).all(|b| matches!(b.kind, BlockKind::Source(_)));
    Some(Found { slot: Slot::Commands { line, sources, within: None }, range: at..end, typed: at..caret })
}

/// The place in the arguments of `command`, whose `(` is at `open`, the
/// token at `start` (a call's `@name` if `call`) is: they are open there.
fn arguments_slot(text: &str, command: &Command, open: usize, start: usize, call: bool) -> Slot {
    let prefix = &text[..start];
    let parsed = args::parse(prefix, open, command.syntax == Syntax::Citations);
    if parsed.end.is_some() {
        return Slot::Nothing;
    }
    slot(&parsed, prefix, command, call)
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
            (Syntax::Plot | Syntax::Table, Some(b'(' | b',')) => {
                let args: Vec<Arg> = parsed.groups.iter().flatten().cloned().collect();
                // One drawing a file starts with its path.
                let from_file = command.syntax == Syntax::Table && args.first().is_some_and(|a| a.key.is_none());
                let keys = if from_file { rinc::tables::FILE_KEYS } else { keys(command) };
                only(Slot::Keys(keys, used(&args)), false)
            }
            (Syntax::Figure | Syntax::Chart | Syntax::Series, Some(b',')) => {
                let args: Vec<Arg> = parsed.groups.iter().flatten().cloned().collect();
                only(Slot::Keys(keys(command), used(&args)), false)
            }
            (Syntax::Figure | Syntax::Chart | Syntax::Plot | Syntax::Table, Some(b'='))
                if key_before() == "caption" =>
            {
                Slot::Format
            }
            _ => Slot::Nothing,
        },
    }
}

/// The keys `command` takes after its first argument.
fn keys(command: &Command) -> &'static [(&'static str, &'static str)] {
    match command.syntax {
        Syntax::Figure => rinc::figures::KEYS,
        Syntax::Chart => rinc::charts::KEYS,
        Syntax::Plot => rinc::plots::KEYS,
        Syntax::Table => rinc::tables::KEYS,
        Syntax::Series => SeriesKind::from_name(command.name).map_or(&[], rinc::charts::series_keys),
        _ => &[],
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
