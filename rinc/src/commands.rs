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
    /// At the start of a line, opening a command block: its body follows,
    /// to `@end(name)`.
    Block,
    /// At the start of a line in the body of the command block named.
    Body(&'static str),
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
    /// A kind, one word: `(note)`.
    Kind,
    /// `key=value`s: `(given="Ada", family="Lovelace")`.
    Keyed,
    /// One string: `("Royal Society")`.
    Name,
    /// Rin text, its markup kept: `(*The* TeXbook)`.
    Text,
    /// A data file's path, then `key=value`s: `("sales.csv", x="month")`.
    Chart,
    /// A column, then `key=value`s: `("revenue", color="red")`.
    Series,
    /// `key=value`s: `(xmin=-5, xmax=5)`.
    Plot,
    /// `key=value`s: `(caption="Speeds", align=[left, right])`.
    Table,
    /// Cells of Rin text, separated by `;`: `(Rust; **12**)`.
    Cells,
    /// A language's name, or nothing: `(rust)`, `()`.
    Language,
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
        name: "math",
        place: Place::Block,
        syntax: Syntax::Nothing,
        usage: "@math()",
        placement: "start a line with it, where the formula goes, and end it with `@end(math)`",
        summary: "a formula, displayed on lines of its own",
    },
    Command {
        name: "chart",
        place: Place::Block,
        syntax: Syntax::Chart,
        usage: "@chart(\"data.csv\", x=\"column\")",
        placement: "start a line with it, where the figure goes, and end it with `@end(chart)`",
        summary: "a chart of a CSV file's data, as a numbered figure",
    },
    Command {
        name: "bar",
        place: Place::Body("chart"),
        syntax: Syntax::Series,
        usage: "@bar(\"column\")",
        placement: "write it on a line of its own, in a chart",
        summary: "the column's values as bars",
    },
    Command {
        name: "line",
        place: Place::Body("chart"),
        syntax: Syntax::Series,
        usage: "@line(\"column\")",
        placement: "write it on a line of its own, in a chart",
        summary: "the column's values as a line",
    },
    Command {
        name: "scatter",
        place: Place::Body("chart"),
        syntax: Syntax::Series,
        usage: "@scatter(\"column\")",
        placement: "write it on a line of its own, in a chart",
        summary: "the column's values as points, over the numbers in `x`",
    },
    Command {
        name: "pie",
        place: Place::Body("chart"),
        syntax: Syntax::Series,
        usage: "@pie(\"column\")",
        placement: "write it on a line of its own, in a chart",
        summary: "the column's values as a pie's slices",
    },
    Command {
        name: "plot",
        place: Place::Block,
        syntax: Syntax::Plot,
        usage: "@plot(xmin=-5, xmax=5)",
        placement: "start a line with it, where the figure goes, and end it with `@end(plot)`",
        summary: "a plot of functions of x, one a line, as a numbered figure",
    },
    Command {
        name: "table",
        place: Place::Block,
        syntax: Syntax::Table,
        usage: "@table()",
        placement: "start a line with it, where the table goes, and end it with `@end(table)`",
        summary: "a table: its rows, to `@end(table)`, or those of a CSV file it names",
    },
    Command {
        name: "header",
        place: Place::Body("table"),
        syntax: Syntax::Cells,
        usage: "@header(a; b)",
        placement: "write it on a line of its own, first in a table",
        summary: "a row of a table's header",
    },
    Command {
        name: "row",
        place: Place::Body("table"),
        syntax: Syntax::Cells,
        usage: "@row(a; b)",
        placement: "write it on a line of its own, in a table",
        summary: "a row of a table, its cells separated by `;`",
    },
    Command {
        name: "code",
        place: Place::Block,
        syntax: Syntax::Language,
        usage: "@code(lang)",
        placement: "start a line with it, where the code goes, and end it with `@end(code)`",
        summary: "code, taken as written, highlighted in its language",
    },
    Command {
        name: "callout",
        place: Place::Block,
        syntax: Syntax::Kind,
        usage: "@callout(note)",
        placement: "start a line with it, where the box goes, and end it with `@end(callout)`",
        summary: "a callout or a math environment, holding blocks",
    },
    Command {
        name: "title",
        place: Place::Body("callout"),
        syntax: Syntax::Text,
        usage: "@title(text)",
        placement: "write it on a line of its own, first in a callout",
        summary: "the callout's title",
    },
    Command {
        name: "end",
        place: Place::Line,
        syntax: Syntax::Label,
        usage: "@end(name)",
        placement: "write it on a line of its own, where the block it names ends",
        summary: "ends the command block it names",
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

/// The command `text` starts with, as a line starts a block, or a command
/// block: `@name(`.
pub fn line_command(text: &str) -> Option<&'static Command> {
    starting(text, |p| matches!(p, Place::Line | Place::Block))
}

/// The command `text` starts with, as a line of the body of the command
/// block `block` starts: `@name(`.
pub fn body_command(text: &str, block: &str) -> Option<&'static Command> {
    starting(text, |p| matches!(p, Place::Body(b) if b == block))
}

/// The command of a place `wanted` keeps that `text` starts with: `@name(`.
fn starting(text: &str, wanted: impl Fn(Place) -> bool) -> Option<&'static Command> {
    let rest = text.strip_prefix('@')?;
    let len = rest.bytes().take_while(u8::is_ascii_alphanumeric).count();
    let c = COMMANDS.iter().find(|c| wanted(c.place) && c.name == &rest[..len])?;
    rest[len..].starts_with('(').then_some(c)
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

    /// A command block `block` holding `body`, as its usage writes it.
    fn block_with(block: &str, body: &str) -> String {
        // A pie names its slices; bars and lines go along x.
        let opener =
            command(block).unwrap().usage.replace("x=", if body.starts_with("@pie") { "category=" } else { "x=" });
        format!("{opener}\n{body}\n@end({block})")
    }

    #[test]
    fn the_parser_reads_each_command_where_the_table_places_it() {
        for c in COMMANDS {
            let src = match c.place {
                Place::Text => format!("See {}.", c.usage),
                // It closes the first command block.
                Place::Line if c.name == "end" => block_with("chart", "@bar(\"column\")"),
                Place::Line => c.usage.to_owned(),
                Place::Block if c.name == "math" => block_with(c.name, "x^2"),
                Place::Block if c.name == "callout" => block_with(c.name, "Text."),
                Place::Block if c.name == "plot" => block_with(c.name, "f(x) = x^2"),
                Place::Block if c.name == "table" => block_with(c.name, "@header(a; b)"),
                Place::Block => block_with(c.name, "@bar(\"column\")"),
                Place::Body("table") if c.name == "row" => block_with("table", "@header(a; b)\n@row(a; b)"),
                Place::Body(block) => block_with(block, c.usage),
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
                (Place::Line, BlockKind::Chart(_)) if c.name == "end" => Some(Syntax::Label),
                (Place::Block, BlockKind::MathBlock { .. }) => Some(Syntax::Nothing),
                (Place::Block, BlockKind::Chart(_)) => Some(Syntax::Chart),
                (Place::Block, BlockKind::Plot(_)) => Some(Syntax::Plot),
                (Place::Block, BlockKind::Table(_)) => Some(Syntax::Table),
                (Place::Body("table"), BlockKind::Table(t)) => {
                    (t.grid().is_some_and(|g| g.rows.len() == if c.name == "row" { 2 } else { 1 }))
                        .then_some(Syntax::Cells)
                }
                (Place::Block, BlockKind::CodeBlock { .. }) => Some(Syntax::Language),
                (Place::Block, BlockKind::Container { kind: Some(_), title: None, .. }) => Some(Syntax::Kind),
                (Place::Body("callout"), BlockKind::Container { title: Some(_), .. }) => Some(Syntax::Text),
                (Place::Body(_), BlockKind::Chart(chart)) => {
                    chart.series.iter().any(|s| s.kind.name() == c.name).then_some(Syntax::Series)
                }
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
            let syntax_errors = crate::block::parse(&src).2;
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
