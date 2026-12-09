//! Rin's commands, `@name(…)`: where each may be written, what its
//! arguments are, how it is used and what it does. The parser dispatches
//! through this table, its errors and help come from it, and completion
//! reads the same entries.

/// Where a command may be written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// In text.
    Text,
    /// At the start of a line: a block of its own.
    Line,
    /// In a source's field.
    Field,
}

/// What a command's arguments are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Syntax {
    /// A label: `(sec-intro)`.
    Label,
    /// Sources separated by `;`, each with `key=value`s after a `,`:
    /// `(a, page="2"; b)`.
    Citations,
    /// An id, then `key=value` fields: `(knuth, type=book, …)`.
    Declaration,
    /// A path, then `key=value`s: `("chart.png", width="60%")`.
    Figure,
    /// Nothing: `()`.
    Nothing,
    /// `key=value`s: `(given="Ada", family="Lovelace")`.
    Keyed,
    /// One string: `("Royal Society")`.
    Name,
    /// Rin text, its markup kept: `(*The* TeXbook)`.
    Text,
}

/// A command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Command {
    pub name: &'static str,
    pub place: Place,
    pub syntax: Syntax,
    /// How it is written.
    pub usage: &'static str,
    /// Where it goes, as help that finds it elsewhere says.
    pub placement: &'static str,
    /// What it does.
    pub summary: &'static str,
}

/// Every command, in the order they are listed.
pub const COMMANDS: &[Command] = &[
    Command {
        name: "ref",
        place: Place::Text,
        syntax: Syntax::Label,
        usage: "@ref(label)",
        placement: "write it in text",
        summary: "refers to what a label marks, by its number or title",
    },
    Command {
        name: "cite",
        place: Place::Text,
        syntax: Syntax::Citations,
        usage: "@cite(source)",
        placement: "write it in text",
        summary: "cites declared sources, and where in them",
    },
    Command {
        name: "source",
        place: Place::Line,
        syntax: Syntax::Declaration,
        usage: "@source(id, type=book, title=\"…\")",
        placement: "start a line with it, at the document's start",
        summary: "declares a source citations name",
    },
    Command {
        name: "img",
        place: Place::Line,
        syntax: Syntax::Figure,
        usage: "@img(\"path\")",
        placement: "start a line with it, where the figure goes",
        summary: "an image, as a numbered figure",
    },
    Command {
        name: "references",
        place: Place::Line,
        syntax: Syntax::Nothing,
        usage: "@references()",
        placement: "write `@references()` on a line of its own, where the list goes",
        summary: "where the list of cited sources goes",
    },
    Command {
        name: "person",
        place: Place::Field,
        syntax: Syntax::Keyed,
        usage: "@person(given=\"Ada\", family=\"Lovelace\")",
        placement: "write it in a source's `authors` or `editors`",
        summary: "a person, by their names",
    },
    Command {
        name: "org",
        place: Place::Field,
        syntax: Syntax::Name,
        usage: "@org(\"Royal Society\")",
        placement: "write it in a source's `authors` or `editors`",
        summary: "an organization, by its name",
    },
    Command {
        name: "format",
        place: Place::Field,
        syntax: Syntax::Text,
        usage: "@format(*text*)",
        placement: "write it as a source's `title` or `container`",
        summary: "text with markup",
    },
];

/// The command named `name`.
pub fn command(name: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.name == name)
}

/// The command `text` starts with, as a line starts a block: `@name(`.
pub fn line_command(text: &str) -> Option<&'static Command> {
    let rest = text.strip_prefix('@')?;
    let c = COMMANDS.iter().find(|c| c.place == Place::Line && rest.starts_with(c.name))?;
    rest[c.name.len()..].starts_with('(').then_some(c)
}

/// The commands text holds, for help: `` `@ref(label)` and `@cite(source)` ``.
pub(crate) fn in_text() -> String {
    let usages: Vec<String> =
        COMMANDS.iter().filter(|c| c.place == Place::Text).map(|c| format!("`{}`", c.usage)).collect();
    match usages.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::{BlockKind, InlineKind, ValueKind, each_inline};

    #[test]
    fn the_parser_reads_each_command_where_the_table_places_it() {
        for c in COMMANDS {
            let src = match c.place {
                Place::Text => format!("See {}.", c.usage),
                Place::Line => c.usage.to_owned(),
                Place::Field => {
                    let field = if c.syntax == Syntax::Text { "container" } else { "authors" };
                    let value = if c.syntax == Syntax::Text { c.usage.to_owned() } else { format!("[{}]", c.usage) };
                    format!("@source(x, type=book, title=\"T\", {field}={value})\n\n@cite(x)")
                }
            };
            let a = crate::analyze(src.as_str());
            let mut kinds = Vec::new();
            each_inline(&a.document().blocks, &mut |i| match &i.kind {
                InlineKind::Ref(_) => kinds.push(Syntax::Label),
                InlineKind::Cite(_) => kinds.push(Syntax::Citations),
                _ => {}
            });
            let found = match (c.place, &a.document().blocks[0].kind) {
                (Place::Text, _) => kinds.first().copied(),
                (Place::Line, BlockKind::Source(_)) => Some(Syntax::Declaration),
                (Place::Line, BlockKind::Figure(_)) => Some(Syntax::Figure),
                (Place::Line, BlockKind::References) => Some(Syntax::Nothing),
                (Place::Field, BlockKind::Source(s)) => match s.fields.last().map(|f| &f.value.kind) {
                    Some(ValueKind::Format(_)) => Some(Syntax::Text),
                    Some(ValueKind::List(v)) => match v.first().map(|v| &v.kind) {
                        Some(ValueKind::Call { name, .. }) if name == c.name => Some(c.syntax),
                        _ => None,
                    },
                    _ => None,
                },
                _ => None,
            };
            assert_eq!(found, Some(c.syntax), "{}", c.name);
            let syntax_errors = crate::block::parse(&src).1;
            assert!(syntax_errors.is_empty(), "{}: {syntax_errors:?}", c.name);
        }
    }

    #[test]
    fn text_names_the_commands_it_holds() {
        let a = crate::analyze("@nope(x)");
        let help = a.diagnostics()[0].help.as_deref().unwrap();
        assert_eq!(help, "text holds `@ref(label)` and `@cite(source)`; write `\\@` for an at sign");
        assert_eq!(command("cite").map(|c| c.place), Some(Place::Text));
        assert_eq!(command("nope"), None);
    }
}
