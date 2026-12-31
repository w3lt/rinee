//! Tables: `@table(caption=…, align=[…]) {#label}`, its rows, `@header(…)`
//! then `@row(…)`, each of cells separated by `;`, then `@end(table)`; or
//! `@table("data.csv", columns=[…], …) {#label}` alone, its rows those of
//! the file, read where files are. What its arguments and rows hold, and
//! which cells join, found once for all that draws them.

use crate::Diagnostic;
use crate::ast::{
    Align, Arg, Cell, CellPlace, Grid, GridRow, Quoted, Span, Table, TableContent, TableFile, Value, ValueKind,
};
use crate::block::{Body, Opener};
use crate::commands::{body_command, line_command};
use crate::inline::{Cells, closing_help};
use crate::scope::ScopeKind;

/// What a table drawing a file takes after its path, each with how it is
/// written.
pub const FILE_KEYS: &[(&str, &str)] = &[
    ("caption", "caption=\"…\", or caption=@format(…) for text with markup"),
    ("columns", "columns=[\"name\", \"price\"]: the file's columns to draw, in order"),
    ("align", "align=[left, right]: how each column aligns, `left`, `center` or `right`"),
];

/// What a table with rows of its own takes, each with how it is written.
pub const KEYS: &[(&str, &str)] = &[
    ("caption", "caption=\"…\", or caption=@format(…) for text with markup"),
    ("align", "align=[left, right]: how each column aligns, `left`, `center` or `right`"),
];

/// How a table drawing a file is written, for help.
const FILE: &str = "write `@table(\"data.csv\")`, the path from the document to the file in quotes";

/// How a table's body is written, for help.
const BODY: &str = "write its header, `@header(a; b)`, then a row a line, `@row(1; 2)`, \
                    and end the table with `@end(table)`";

/// A table has at most this many times as many cells as its source has
/// bytes. One with a cell for each `;` never does: only rows with most
/// cells missing could make a small text a huge table.
const MOST: usize = 4;

/// A row, as it is written.
struct Row {
    row: GridRow,
    header: bool,
    /// Whether its last cells may be missing: it, or something in it, isn't
    /// closed.
    cut: bool,
}

/// What a table's body holds: its rows, and the lines that are none.
#[derive(Default)]
pub(crate) struct Written {
    rows: Vec<Row>,
    others: Vec<Span>,
}

/// Whether a table of the arguments `args` draws a file: it starts with
/// its path, and has no body.
pub(crate) fn draws_file(args: &[Arg]) -> bool {
    args.first().is_some_and(|a| a.key.is_none())
}

/// The rows a table's body holds, each a `@header(…)` or a `@row(…)` that
/// starts a line and may take several; blank lines may come between them.
/// Anything else is an error.
pub(crate) fn body(b: &mut Body<'_, '_>) -> Written {
    let src = b.src();
    let mut written = Written { rows: Vec::new(), others: Vec::new() };
    while let Some(line) = b.line() {
        let text = &src[line.clone()];
        if text.trim().is_empty() {
            continue;
        }
        if let Some(command) = body_command(text, "table") {
            written.rows.push(row(b, line, command.name));
            continue;
        }
        let shown = line.start + text.len() - text.trim_start().len()..line.start + text.trim_end().len();
        let d = match line_command(text).filter(|c| c.name == "end") {
            Some(_) => {
                Diagnostic::error(shown.clone(), format!("`{}` doesn't close this `@table(…)`", text.trim_end()))
                    .help("end the table with `@end(table)`")
            }
            None => {
                let what = "a table holds its rows, each a `@header(…)` or `@row(…)`";
                Diagnostic::error(shown.clone(), what).help(BODY)
            }
        };
        b.out.report(d);
        written.others.push(shown);
    }
    written
}

/// The row `@name(…)` from `line`, to the `)` closing it. A line starting
/// another row ends one left open, as the table's end does.
fn row(b: &mut Body<'_, '_>, line: Span, name: &str) -> Row {
    let src = b.src();
    let opening = line.start..line.start + 1 + name.len() + 1;
    let mark = b.out.mark();
    let mut cells = Cells::from(opening.end);
    let mut text = opening.end..line.end;
    let close = loop {
        if let Some(close) = cells.line(src, text.clone(), b.out) {
            break Some(close);
        }
        let Some(next) = b.line() else { break None };
        if body_command(&src[next.clone()], "table").is_some() {
            b.put_back(next);
            break None;
        }
        text = next;
    };
    let end = close.unwrap_or(text.end);
    let has_parens = cells.has_parens;
    let cells = cells.end(src, end);
    // Something left open on a line took the rest of it, maybe the row's
    // `)`: that is what is wrong with the row.
    let open = b.out.unclosed_since(mark);
    let cut = close.is_none() || open.is_some();
    if close.is_none() {
        let cause = b.out.diagnostics_since(mark).iter().find(|d| Some(d.span.start) == open).cloned();
        b.out.forget_diagnostics(mark);
        b.out.report(cause.unwrap_or_else(|| {
            Diagnostic::error(opening.clone(), format!("`@{name}(` isn't closed")).help(closing_help(has_parens))
        }));
    }
    let closer = close.map(|c| c..c + 1);
    let end = closer.as_ref().map_or(end, |c| c.end);
    b.out.scope(ScopeKind::Row, opening, line.start + 1 + name.len() + 1..close.unwrap_or(end), closer);
    if close.is_some() {
        let after = &src[end..text.end];
        if !after.trim().is_empty() {
            let at = text.end - after.trim_start().len()..end + after.trim_end().len();
            let d = Diagnostic::error(at, format!("nothing may follow `@{name}(…)` on its line"));
            b.out.report(d.help("put a row on a line of its own"));
        }
    }
    Row { row: GridRow { span: line.start..end, cells }, header: name == "header", cut }
}

/// The table its `opener` and what is `written` in its body describe, in
/// `src`; what is wrong goes to `out`. How its rows fit is checked only
/// when `closed`: what an unclosed body holds isn't checked.
pub(crate) fn table(src: &str, opener: Opener, written: Written, closed: bool, out: &mut Vec<Diagnostic>) -> Table {
    let Opener { opening, mut args, label } = opener;
    let mut wrong = Vec::new();
    let mut content = if draws_file(&args) {
        TableContent::File(file(args.remove(0), out))
    } else {
        TableContent::Rows(grid(src, &(opening.start..opening.end - 1), written, &mut wrong))
    };
    let from_file = matches!(content, TableContent::File(_));
    let keys = if from_file { FILE_KEYS } else { KEYS };
    let (mut aligns, mut align_span, mut caption) = (Vec::new(), None, None);
    let mut set: Vec<String> = Vec::new();
    for arg in args {
        let Some(key) = arg.key.clone() else {
            let d = Diagnostic::error(arg.span, "after its path, a table takes `key=value`");
            out.push(d.help(FILE));
            continue;
        };
        if !from_file && key == "columns" {
            let d = Diagnostic::error(arg.span, "`columns` picks from a file, and this table has none");
            out.push(
                d.help("write the file's path first, `@table(\"data.csv\", columns=[\"name\"])`, or leave it out"),
            );
            continue;
        }
        if !keys.iter().any(|(k, _)| *k == key) {
            let keys: Vec<String> = keys.iter().map(|(k, _)| format!("`{k}`")).collect();
            let d = Diagnostic::error(arg.span, format!("a table has no `{key}`"));
            out.push(d.help(format!("it takes {}", keys.join(", "))));
            continue;
        }
        if set.contains(&key) {
            out.push(Diagnostic::error(arg.span, format!("`{key}` is set twice")).help("set each once"));
            continue;
        }
        let value = arg.value;
        match (key.as_str(), &mut content) {
            ("caption", _) => caption = crate::figures::caption(value, out),
            ("columns", TableContent::File(file)) => file.columns = columns(value, out),
            _ => {
                let at = value.span.clone();
                if let Some(given) = self::aligns(value, out) {
                    (aligns, align_span) = (given, Some(at));
                }
            }
        }
        set.push(key);
    }
    // How many columns it has, as far as its source shows.
    let columns = match &content {
        TableContent::Rows(grid) => Some(grid.columns),
        TableContent::File(file) => file.columns.as_ref().map(Vec::len),
    };
    if let Some(columns) = columns {
        if let Some(at) = &align_span
            && columns > 0
        {
            wrong.extend(misaligned(&aligns, columns, at));
        }
        aligns.resize(columns, Align::default());
    }
    if closed {
        out.append(&mut wrong);
    }
    Table { content, aligns, align_span, caption, label }
}

/// The error of `align`'s list at `at` having another length than the
/// table's `columns`, if it has.
pub fn misaligned(aligns: &[Align], columns: usize, at: &Span) -> Option<Diagnostic> {
    let given = aligns.len();
    let entries = if given == 1 { "entry" } else { "entries" };
    let wrong = format!("`align` has {given} {entries}; the table has {}", counted(columns, "column"));
    (given != columns).then(|| {
        Diagnostic::error(at.clone(), wrong)
            .help("write one for each column, or leave `align` out: all are `left` then")
    })
}

/// The file the unkeyed argument `arg` names; what is wrong with it goes to
/// `out`.
fn file(arg: Arg, out: &mut Vec<Diagnostic>) -> TableFile {
    let path_span = arg.value.span;
    let path = match arg.value.kind {
        ValueKind::Str(path) => {
            if path.trim().is_empty() {
                let d = Diagnostic::error(path_span.clone(), "a table's path names its data file");
                out.push(d.help(FILE));
            }
            path
        }
        _ => {
            out.push(Diagnostic::error(path_span.clone(), "a table's file is a string").help(FILE));
            String::new()
        }
    };
    TableFile { path, path_span, columns: None }
}

/// The names of columns the list `value` holds, but those that aren't
/// strings; what is wrong with it goes to `out`. `None` if it is no list.
fn columns(value: Value, out: &mut Vec<Diagnostic>) -> Option<Vec<Quoted>> {
    const HELP: &str = "write `columns=[\"name\", \"price\"]`, each as the file's first row has it";
    let ValueKind::List(entries) = value.kind else {
        out.push(Diagnostic::error(value.span, "`columns` is a list").help(HELP));
        return None;
    };
    if entries.is_empty() {
        out.push(Diagnostic::error(value.span, "`columns` names a column or more").help(HELP));
    }
    let mut names: Vec<Quoted> = Vec::with_capacity(entries.len());
    let mut seen = std::collections::HashSet::new();
    for Value { kind, span } in entries {
        let ValueKind::Str(value) = kind else {
            out.push(Diagnostic::error(span, "a column's name is a string").help(HELP));
            continue;
        };
        if value.is_empty() {
            out.push(Diagnostic::error(span.clone(), "a column's name isn't empty").help(HELP));
        } else if !seen.insert(value.clone()) {
            let d = Diagnostic::error(span.clone(), format!("the column `{value}` is drawn already"));
            out.push(d.help("name each column once"));
        }
        names.push(Quoted { value, span });
    }
    Some(names)
}

/// `2 cells`, `1 cell`.
fn counted(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// The alignments the list `value` holds, one that isn't one `left`; what
/// is wrong with it goes to `out`. `None` if it is no list.
fn aligns(value: Value, out: &mut Vec<Diagnostic>) -> Option<Vec<Align>> {
    let ValueKind::List(entries) = value.kind else {
        let d = Diagnostic::error(value.span, "`align` is a list");
        out.push(d.help("write `align=[left, right]`, one for each column"));
        return None;
    };
    let align = |entry: Value| {
        let word = if let ValueKind::Name(word) = &entry.kind { word.as_str() } else { "" };
        match word {
            "left" => Align::Left,
            "center" => Align::Center,
            "right" => Align::Right,
            _ => {
                let d = Diagnostic::error(entry.span, "an alignment is `left`, `center` or `right`");
                out.push(d.help("write it in lower case, without quotes"));
                Align::default()
            }
        }
    };
    Some(entries.into_iter().map(align).collect())
}

/// The grid of the rows `written`, all as wide as the first: cells missing
/// are empty, and those past the last column are left out. What is wrong
/// goes to `out`; `name` is the table's `@table`.
fn grid(src: &str, name: &Span, written: Written, out: &mut Vec<Diagnostic>) -> Grid {
    let Written { rows, others: mut omitted } = written;
    let headers = rows.iter().take_while(|r| r.header).count();
    if headers == 0 {
        out.push(Diagnostic::error(name.clone(), "a table starts with a `@header(…)`").help(BODY));
    }
    // A row cut short doesn't say how wide the table is, if another does.
    let first = rows.iter().find(|r| !r.cut).or(rows.first());
    let mut columns = first.map_or(0, |r| r.row.cells.len());
    if let (Some(first), Some(last)) = (rows.first(), rows.last()) {
        let bytes = last.row.span.end - first.row.span.start;
        columns = columns.min((MOST * bytes / rows.len()).max(1));
    }
    let mut grid = Vec::with_capacity(rows.len());
    for (n, Row { mut row, header, cut }) in rows.into_iter().enumerate() {
        if header && n >= headers {
            let at = row.span.start..row.span.start + "@header".len();
            let d = Diagnostic::error(at, "a table's headers come before its rows");
            out.push(d.help("move it above the first `@row(…)`"));
        }
        let count = row.cells.len();
        let wrong = format!("this row has {}; the table has {columns}", counted(count, "cell"));
        if count < columns {
            let end = row.span.end;
            if !cut {
                let d = Diagnostic::error(end - 1..end, wrong);
                out.push(d.help("write a `;` for each cell, an empty one too"));
            }
            // After the last cell, before the `)`.
            let at = row.cells.last().map_or(end, |c| c.extent.end);
            row.cells
                .resize(columns, Cell { extent: at..at, span: at..at, content: Vec::new(), place: CellPlace::ONE });
        } else if count > columns {
            let left_out = row.cells.split_off(columns);
            // Each with the `;` before it, as it may be empty.
            omitted.extend(left_out.iter().map(|c| c.extent.start - 1..c.span.end.max(c.extent.start)));
            let texts = left_out[0].span.start..left_out[left_out.len() - 1].span.end;
            let at = if texts.is_empty() { omitted[omitted.len() - left_out.len()].clone() } else { texts };
            if !cut {
                let d = Diagnostic::error(at, wrong);
                out.push(d.help("write `\\;` for a semicolon in a cell"));
            }
        }
        grid.push(row);
    }
    omitted.sort_by_key(|o| o.start);
    merge(&mut grid, headers, src, out);
    Grid { columns, headers, rows: grid, omitted }
}

/// How a cell joins another: one of only `<` its left neighbour, one of
/// only `^` the one above.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Join {
    Left,
    Up,
}

/// Merges the cells of `rows` that say so, all as wide as the first, the
/// first `headers` of them the header. `text` is the document's. A cell
/// that can't be merged is text, and an error in `errors`.
fn merge(rows: &mut [GridRow], headers: usize, text: &str, errors: &mut Vec<Diagnostic>) {
    let columns = rows.first().map_or(0, |r| r.cells.len());
    let at = |r: usize, c: usize| r * columns + c;
    // Each cell's group, by the place of the cell it began with; those are
    // the only ones that aren't joined. A cell joins one before it, so the
    // group is known by then.
    let mut groups: Vec<usize> = Vec::with_capacity(rows.len() * columns);
    // Each group's last row and column, how many cells it has, and the
    // first that joined it.
    let mut sizes: Vec<(usize, usize, usize, usize)> = Vec::with_capacity(rows.len() * columns);
    for (r, row) in rows.iter().enumerate() {
        for (c, cell) in row.cells.iter().enumerate() {
            let join = match &text[cell.span.clone()] {
                "<" => Some(Join::Left),
                "^" => Some(Join::Up),
                _ => None,
            };
            let to = match join {
                Some(Join::Left) if c > 0 => Ok(Some(at(r, c - 1))),
                Some(Join::Left) => Err("no cell on its left to join"),
                Some(Join::Up) if r == 0 => Err("no cell above to join"),
                Some(Join::Up) if r == headers => Err("a header cell can't join a row's"),
                Some(Join::Up) => Ok(Some(at(r - 1, c))),
                None => Ok(None),
            };
            let to = to.unwrap_or_else(|why| {
                errors.push(Diagnostic::error(cell.span.clone(), why));
                None
            });
            let here = at(r, c);
            let group = to.map_or(here, |to| groups[to]);
            groups.push(group);
            sizes.push((r, c, 1, here));
            if group != here {
                let (last_row, last_column, count, first) = &mut sizes[group];
                *last_row = r;
                *last_column = (*last_column).max(c);
                if *count == 1 {
                    *first = here;
                }
                *count += 1;
            }
        }
    }
    // A cell joins to the right of or below its group's first, so a group
    // with as many cells as its rows and columns hold is a rectangle.
    let size = |group: usize| {
        let (last_row, last_column, count, first) = sizes[group];
        let (rows, across) = (last_row - group / columns + 1, last_column - group % columns + 1);
        (rows * across == count).then_some((across, rows)).ok_or(first)
    };
    for (r, row) in rows.iter_mut().enumerate() {
        for (c, cell) in row.cells.iter_mut().enumerate() {
            let (here, group) = (at(r, c), groups[at(r, c)]);
            cell.place = match size(group) {
                Ok((columns, rows)) if here == group => CellPlace::Own { columns, rows },
                Ok(_) => {
                    cell.content.clear();
                    CellPlace::Joined { row: group / columns, column: group % columns }
                }
                Err(first) => {
                    if here == first {
                        errors.push(Diagnostic::error(cell.span.clone(), "these merged cells don't form a rectangle"));
                    }
                    CellPlace::ONE
                }
            };
        }
    }
}

impl Grid {
    /// Whether its rows are each of its cells, a grid without rows without
    /// columns; and its merged cells whole rectangles inside the header or
    /// the body, which don't overlap: each cell one covers says so, and no
    /// other does. It looks at each cell once.
    pub fn check(&self) -> bool {
        let Grid { columns, headers, rows, .. } = self;
        if rows.is_empty() != (*columns == 0) || *headers > rows.len() || rows.iter().any(|r| r.cells.len() != *columns)
        {
            return false;
        }
        let (mut joined, mut covered) = (0, 0);
        for (r, row) in rows.iter().enumerate() {
            for (c, cell) in row.cells.iter().enumerate() {
                let CellPlace::Own { columns: across, rows: down } = cell.place else {
                    joined += 1;
                    continue;
                };
                let last = if r < *headers { *headers } else { rows.len() };
                let (Some(right), Some(foot)) = (c.checked_add(across), r.checked_add(down)) else { return false };
                if across == 0 || down == 0 || right > *columns || foot > last {
                    return false;
                }
                for (i, row) in rows[r..foot].iter().enumerate() {
                    // Past the first cell itself.
                    for cell in &row.cells[c + usize::from(i == 0)..right] {
                        if cell.place != (CellPlace::Joined { row: r, column: c }) {
                            return false;
                        }
                        covered += 1;
                    }
                }
            }
        }
        joined == covered
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::{BlockKind, Inline, InlineKind, plain_text};

    /// The table `src` starts with, and what is wrong with the document.
    fn read(src: &str) -> (Table, Vec<(String, String)>) {
        let a = crate::analyze(src);
        a.validate().unwrap_or_else(|e| panic!("{src:?}: {e:?}"));
        let BlockKind::Table(t) = &a.document().blocks[0].kind else { panic!("{:?}", a.document().blocks) };
        let wrong = a.diagnostics().iter().map(|d| (src[d.span.clone()].to_owned(), d.message.clone())).collect();
        (t.clone(), wrong)
    }

    /// The file the table of `args` and nothing else draws, how its columns
    /// align, and what is wrong with it.
    fn file(args: &str) -> (TableFile, Vec<Align>, Vec<(String, String)>) {
        let (t, wrong) = read(&format!("@table({args})"));
        let TableContent::File(file) = t.content else { panic!("{args}: {:?}", t.content) };
        (file, t.aligns, wrong)
    }

    #[test]
    fn a_table_that_names_a_file_first_draws_it_and_has_no_body() {
        let src =
            "@table(\"data/a.csv\", columns=[\"b\", \"a\"], align=[right, left], caption=\"C\") {#t}\nText\n\n# After";
        let (t, wrong) = read(src);
        assert!(wrong.is_empty(), "{wrong:?}");
        assert_eq!((t.label.as_deref(), &t.aligns[..]), (Some("t"), &[Align::Right, Align::Left][..]));
        let drawn = t.file().unwrap();
        assert_eq!((drawn.path.as_str(), &src[drawn.path_span.clone()]), ("data/a.csv", "\"data/a.csv\""));
        let columns: Vec<&str> = drawn.columns.iter().flatten().map(|c| c.value.as_str()).collect();
        assert_eq!(columns, ["b", "a"]);
        let blocks = crate::analyze(src).document().blocks.clone();
        assert_eq!((blocks.len(), &src[blocks[0].span.clone()]), (3, src.lines().next().unwrap()));
        // Its arguments may take lines, and it may end the document or a callout.
        let (alone, aligns, wrong) = file("\n  \"a.csv\",\n  align=[right]\n");
        assert_eq!((alone.columns, aligns, wrong), (None, vec![Align::Right], vec![]));
        let a = crate::analyze("@callout(note)\n@table(\"a.csv\")\n@end(callout)");
        assert!(a.diagnostics().is_empty(), "{:?}", a.diagnostics());
    }

    #[test]
    fn a_files_table_is_checked_as_far_as_its_source_shows() {
        let one = |at: &str, message: &str| vec![(at.to_owned(), message.to_owned())];
        for (args, at, message) in [
            ("a.csv", "a.csv", "a table's file is a string"),
            ("\" \"", "\" \"", "a table's path names its data file"),
            ("\"a.csv\", 3", "3", "after its path, a table takes `key=value`"),
            ("\"a.csv\", rows=3", "rows=3", "a table has no `rows`"),
            ("\"a.csv\", columns=\"b\"", "\"b\"", "`columns` is a list"),
            ("\"a.csv\", columns=[]", "[]", "`columns` names a column or more"),
            ("\"a.csv\", columns=[b]", "b", "a column's name is a string"),
            ("\"a.csv\", columns=[\"b\", \"\"]", "\"\"", "a column's name isn't empty"),
            ("\"a.csv\", columns=[\"b\", \"c\", \"b\"]", "\"b\"", "the column `b` is drawn already"),
            (
                "\"a.csv\", columns=[\"b\"], align=[left, right]",
                "[left, right]",
                "`align` has 2 entries; the table has 1 column",
            ),
            // Before what it is checked against, too.
            (
                "\"a.csv\", align=[left], columns=[\"b\", \"c\"]",
                "[left]",
                "`align` has 1 entry; the table has 2 columns",
            ),
        ] {
            assert_eq!(file(args).2, one(at, message), "{args}");
        }
        // How many columns the file has isn't known here.
        assert_eq!(file("\"a.csv\", align=[left, right, left]").2, []);
        let (_, wrong) = read("@table(columns=[\"a\"])\n@header(a)\n@end(table)");
        assert_eq!(wrong, one("columns=[\"a\"]", "`columns` picks from a file, and this table has none"));
    }

    #[test]
    fn a_files_table_has_no_end() {
        let end = ("@end(table)".to_owned(), "a table with a file has no `@end(table)`".to_owned());
        assert_eq!(read("@table(\"a.csv\")\n@end(table)").1, std::slice::from_ref(&end));
        assert_eq!(read("@table(\"a.csv\")\n\n@end(table)\n\nText").1, std::slice::from_ref(&end));
        let row = ("@row".to_owned(), "`@row(…)` goes in a table".to_owned());
        assert_eq!(read("@table(\"a.csv\")\n@row(1)\n@end(table)").1, [row, end.clone()]);
        // Another's isn't its own.
        let closes = ("@end(table)".to_owned(), "`@end(table)` closes nothing".to_owned());
        assert_eq!(read("@table(\"a.csv\")\n\nText\n\n@end(table)").1, [closes]);
        // Left open, it takes the document's rest and draws its file.
        let (t, wrong) = read("@table(\"a.csv\", align=[left\n\nText");
        assert_eq!(wrong, [("@table(".to_owned(), "`@table(` isn't closed".to_owned())]);
        assert!(matches!(t.content, TableContent::File(f) if f.path == "a.csv"));
    }

    /// The text of each row's cells, of a table with nothing wrong.
    fn cells(rows: &str) -> Vec<Vec<String>> {
        let (t, wrong) = read(&format!("@table()\n{rows}\n@end(table)"));
        assert!(wrong.is_empty(), "{rows}: {wrong:?}");
        texts(&t)
    }

    /// The rows of `t`, which has them.
    fn grid_of(t: &Table) -> &Grid {
        t.grid().unwrap_or_else(|| panic!("{:?}", t.content))
    }

    fn texts(t: &Table) -> Vec<Vec<String>> {
        grid_of(t).rows.iter().map(|r| r.cells.iter().map(|c| plain_text(&c.content)).collect()).collect()
    }

    fn row_of(cells: &str) -> Vec<String> {
        self::cells(&format!("@header({cells})")).remove(0)
    }

    #[test]
    fn a_table_is_its_rows_a_caption_alignments_and_a_label() {
        let src = "@table(caption=@format(Sp*ee*ds), align=[left, center, right]) {#tbl-a}\n@header(Tool; A; B)\n\n\
                   @header(^; C; D)\n@row(x; 1; 2)\n@end(table)\nafter";
        let (t, wrong) = read(src);
        assert!(wrong.is_empty(), "{wrong:?}");
        assert_eq!((grid_of(&t).columns, grid_of(&t).headers, grid_of(&t).rows.len()), (3, 2, 3));
        assert_eq!(t.aligns, [Align::Left, Align::Center, Align::Right]);
        assert_eq!((plain_text(t.caption_inlines()), t.label.as_deref()), ("Speeds".into(), Some("tbl-a")));
        assert_eq!(&src[grid_of(&t).rows[2].span.clone()], "@row(x; 1; 2)");
        let cell = &grid_of(&t).rows[2].cells[1];
        assert_eq!((&src[cell.extent.clone()], &src[cell.span.clone()]), (" 1", "1"));
        assert_eq!(grid_of(&t).rows[0].cells[0].place, CellPlace::Own { columns: 1, rows: 2 });
        // Every column is left unless told; a header is enough.
        assert_eq!(read("@table()\n@header(a; b)\n@end(table)").0.aligns, [Align::Left; 2]);
        // In a callout too.
        let a = crate::analyze("@callout(note)\n@table()\n@header(a)\n@end(table)\n@end(callout)");
        assert!(a.diagnostics().is_empty(), "{:?}", a.diagnostics());
    }

    #[test]
    fn semicolons_separate_cells_but_not_inside_what_holds_them() {
        assert_eq!(row_of("France; 1,200.50; \"Paris\""), ["France", "1,200.50", "\"Paris\""]);
        assert_eq!(row_of("Note; First\\; second; Done"), ["Note", "First; second", "Done"]);
        assert_eq!(row_of("Rust; `let x = 42;`; Example"), ["Rust", "let x = 42;", "Example"]);
        assert_eq!(row_of("[Example](https://example.com/a;b); URL"), ["Example", "URL"]);
        assert_eq!(row_of("Rust;; 4 MB"), ["Rust", "", "4 MB"]);
        assert_eq!(row_of("f(a; b); c"), ["f(a; b)", "c"]);
        assert_eq!(row_of("f\\(a; b\\); c"), ["f(a", "b)", "c"]);
        assert_eq!(row_of("**a; b**"), ["**a", "b**"]);
        assert_eq!(row_of("a\\\\; b"), ["a\\", "b"]);
        assert_eq!(row_of("a; b;"), ["a", "b", ""]);
        assert_eq!(row_of("a ;"), ["a", ""]);
        assert_eq!(row_of(""), [""]);
        assert_eq!(row_of("a | b; @"), ["a | b", "@"]);
        // Styles are each cell's own.
        let (t, _) = read("@table()\n@header(*a*; ==b==)\n@end(table)");
        let kinds: Vec<_> = grid_of(&t).cells().map(|c| &c.content[0].kind).collect();
        assert!(matches!(kinds[..], [InlineKind::Emph(_), InlineKind::Highlight(_)]), "{kinds:?}");
    }

    #[test]
    fn a_row_may_take_lines_whose_breaks_are_spaces() {
        assert_eq!(row_of("\n  a\n  b c;\n\n  d\n\n\n  e\n"), ["a b c", "d e"]);
        assert_eq!(row_of("f(a;\nb); c"), ["f(a; b)", "c"]);
        // A `\` ending a line is one.
        assert_eq!(row_of("a\\\nb; c"), ["a\\ b", "c"]);
        // Styles end at their line's end, as in a paragraph.
        assert_eq!(row_of("*a\nb*; c"), ["*a b*", "c"]);
        let src = "@table()\n@header(a\n  b; c)\n@end(table)";
        let (t, _) = read(src);
        let spans: Vec<_> = grid_of(&t).rows[0].cells[0].content.iter().map(|i| &src[i.span.clone()]).collect();
        assert_eq!(spans, ["a", "\n  ", "b"]);
    }

    /// What is wrong with a table of `rows`, and its cells.
    fn wrong(rows: &str) -> (Vec<Vec<String>>, Vec<(String, String)>) {
        let (t, wrong) = read(&format!("@table()\n{rows}\n@end(table)"));
        (texts(&t), wrong)
    }

    #[test]
    fn rows_of_another_width_are_padded_or_cut_and_an_error() {
        let one = |at: &str, message: &str| vec![(at.to_owned(), message.to_owned())];
        let (cells, errors) = wrong("@header(a; b; c)\n@row(1; 2)");
        assert_eq!(
            (&cells[1][..], errors),
            (&["1".into(), "2".into(), String::new()][..], one(")", "this row has 2 cells; the table has 3"))
        );
        let (cells, errors) = wrong("@header(a; b)\n@row(1; 2; 3 ; 4)");
        assert_eq!(
            (&cells[1][..], errors),
            (&["1".into(), "2".into()][..], one("3 ; 4", "this row has 4 cells; the table has 2"))
        );
        assert_eq!(wrong("@header(a)\n@row(1;)").1, one(";", "this row has 2 cells; the table has 1"));
        assert_eq!(wrong("@header(a; b)\n@row()").1, one(")", "this row has 1 cell; the table has 2"));
        let src = "@table()\n@header(a)\n@row(1; 2 ;)\nnot a row\n@row(3)\n@end(table)";
        let omitted: Vec<_> = grid_of(&read(src).0).omitted.iter().map(|o| &src[o.clone()]).collect();
        assert_eq!(omitted, ["; 2", ";", "not a row"]);
    }

    #[test]
    fn a_header_comes_first_and_only_rows_are_a_tables() {
        let one = |at: &str, message: &str| vec![(at.to_owned(), message.to_owned())];
        assert_eq!(wrong("@row(1)").1, one("@table", "a table starts with a `@header(…)`"));
        assert_eq!(wrong("").1, one("@table", "a table starts with a `@header(…)`"));
        assert_eq!(
            wrong("@header(a)\n@row(1)\n@header(b)").1,
            one("@header", "a table's headers come before its rows")
        );
        assert_eq!(
            wrong("@header(a)\n| b |").1,
            one("| b |", "a table holds its rows, each a `@header(…)` or `@row(…)`")
        );
        assert_eq!(wrong("@header(a) b").1, one("b", "nothing may follow `@header(…)` on its line"));
        assert_eq!(
            wrong("@header(a)\n@end(chart)").1,
            one("@end(chart)", "`@end(chart)` doesn't close this `@table(…)`")
        );
        let a = crate::analyze("Text @row(1)");
        assert_eq!(a.diagnostics()[0].message, "`@row(…)` goes in a table");
        // Markdown's are text.
        let a = crate::analyze("| a | b |\n|---|---|\n| 1 | 2 |");
        assert!(a.diagnostics().is_empty() && matches!(a.document().blocks[0].kind, BlockKind::Paragraph(_)));
    }

    /// Whatever a row leaves open, the next is as it is written, and what
    /// is wrong is said once.
    #[test]
    fn a_row_left_open_ends_before_the_next() {
        let next = ["3".to_owned(), "4".to_owned()];
        for (open, at, message) in [
            ("@row(1; 2", "@row(", "`@row(` isn't closed"),
            ("@row(1; 2 (x)", "@row(", "`@row(` isn't closed"),
            ("@row(1; `2)", "`", "this code isn't closed on its line"),
            ("@row($1; 2)", "$", "this `$` opens a formula that isn't closed on its line"),
            ("@row(1; @cite(a; 2", "@cite(", "`@cite(` isn't closed"),
        ] {
            let (cells, errors) = wrong(&format!("@header(a; b)\n{open}\n@row(3; 4)"));
            assert_eq!((cells.len(), &cells[2][..]), (3, &next[..]), "{open}");
            assert_eq!(errors, [(at.to_owned(), message.to_owned())], "{open}");
        }
        // The last ends with its table.
        let (t, errors) = read("@table()\n@header(a; b)\n@row(1; 2\n@end(table)");
        assert_eq!((texts(&t)[1].as_slice(), errors.len()), (&["1".to_owned(), "2".into()][..], 1));
        // One cut short doesn't say how wide the others are.
        let (cells, errors) = wrong("@header(a; `b; c)\n@row(1; 2; 3)");
        assert_eq!((&cells[1][..], errors.len()), (&["1".to_owned(), "2".into(), "3".into()][..], 1));
        // Nor is what a table left open holds checked for its fit.
        assert_eq!(read("@table(align=[left])\n@header(a; b)\n@row(1)").1.len(), 1);
        // A `(` of the text is what may have taken the row's `)`, on
        // whatever line it is.
        let help = |row: &str| {
            let a = crate::analyze(format!("@table()\n@header({row}\n@end(table)"));
            a.diagnostics()[0].help.clone().unwrap()
        };
        assert_eq!(help("f(a\nb)"), closing_help(true));
        assert_eq!(help("a\nb"), closing_help(false));
        // One with something open but closed later isn't short of cells.
        assert_eq!(wrong("@header(a; b)\n@row(`1; 2\n)").1.len(), 1);
    }

    #[test]
    fn alignments_are_words_one_a_column() {
        let errors = |align: &str| read(&format!("@table(align={align})\n@header(a; b; c)\n@end(table)")).1;
        let one = |at: &str, message: &str| vec![(at.to_owned(), message.to_owned())];
        assert_eq!(errors("[left, right]"), one("[left, right]", "`align` has 2 entries; the table has 3 columns"));
        assert_eq!(errors("[left]"), one("[left]", "`align` has 1 entry; the table has 3 columns"));
        assert_eq!(errors("[left, Right, center]"), one("Right", "an alignment is `left`, `center` or `right`"));
        assert_eq!(
            errors("[left, \"right\", center]"),
            one("\"right\"", "an alignment is `left`, `center` or `right`")
        );
        assert_eq!(errors("left"), one("left", "`align` is a list"));
        // The columns missing are left, those past the last are none.
        let aligns = |align: &str| read(&format!("@table(align={align})\n@header(a; b)\n@end(table)")).0.aligns;
        assert_eq!(aligns("[right]"), [Align::Right, Align::Left]);
        assert_eq!(aligns("[right, no, right]"), [Align::Right, Align::Left]);
        for (args, at, message) in [
            ("width=\"5cm\"", "width=\"5cm\"", "a table has no `width`"),
            ("caption=\"a\", caption=\"b\"", "caption=\"b\"", "`caption` is set twice"),
        ] {
            assert_eq!(read(&format!("@table({args})\n@header(a)\n@end(table)")).1, one(at, message));
        }
    }

    /// As it is written, a letter at a time: none makes the parser fail, or
    /// an analysis that isn't valid.
    #[test]
    fn a_table_half_written_is_read() {
        let src = "@table(align=[left, right]) {#t}\n@header(a; `b`)\n@row(<; $x$\n)\n@row(^; é)\n@end(table)\n";
        for (end, _) in src.char_indices() {
            crate::analyze(&src[..end]).validate().unwrap_or_else(|e| panic!("{:?}: {e:?}", &src[..end]));
        }
        assert_eq!(*grid_of(&read("@table()").0), Grid::default());
        assert_eq!(read("@table()\n@header(a; b)").1, [("@table".into(), "`@table(…)` isn't closed".into())]);
    }

    #[test]
    fn a_small_text_is_no_huge_table() {
        let rows = 20_000;
        let src = format!("@table()\n@header({})\n{}@end(table)", ";".repeat(200_000), "@row()\n".repeat(rows));
        let start = std::time::Instant::now();
        let (t, wrong) = read(&src);
        assert!(!wrong.is_empty() && grid_of(&t).columns * rows <= MOST * src.len(), "{}", grid_of(&t).columns);
        assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
        // One typed row by row is as wide as its header.
        let src = format!("@table()\n@header({})\n{}@end(table)", "a; ".repeat(20), "@row()\n".repeat(100));
        assert_eq!(grid_of(&read(&src).0).columns, 21);
    }

    #[test]
    fn random_rows_leave_the_next_as_it_is() {
        const PARTS: [&str; 22] = [
            "a", " ", ";", "\\;", "(", ")", "`", "$", "*", "**", "[", "](", "{red}", "{/}", "@cite(", "@ref(", "\"",
            "\\", "\n", "<", "^", "é",
        ];
        let mut seed = 3_u64;
        for _ in 0..20_000 {
            let mut row = String::new();
            for _ in 0..12 {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                row += PARTS[(seed >> 33) as usize % PARTS.len()];
            }
            let src = format!("@table()\n@header(a; b)\n@row({row}\n@row(3; 4)\n@end(table)");
            let (t, _) = read(&src);
            assert_eq!(texts(&t).last().unwrap(), &["3", "4"], "{row:?}");
            assert_eq!((grid_of(&t).headers, grid_of(&t).rows.len()), (1, 3), "{row:?}");
        }
    }

    #[test]
    fn a_cells_text_has_no_spaces_around_it() {
        let (t, _) = read("@table()\n@header(  a *b* ; $x$ ;\n c \n)\n@end(table)");
        let content: Vec<Vec<&InlineKind>> =
            grid_of(&t).cells().map(|c| c.content.iter().map(|i: &Inline| &i.kind).collect()).collect();
        assert!(matches!(&content[0][..], [InlineKind::Text(a), InlineKind::Emph(_)] if a == "a "), "{content:?}");
        assert!(matches!(&content[1][..], [InlineKind::Math { .. }]), "{content:?}");
        assert!(matches!(&content[2][..], [InlineKind::Text(c)] if c == "c"), "{content:?}");
    }

    /// A grid of the cells in `text`, by line, and what is wrong with it.
    fn grid(text: &str, headers: usize) -> (Grid, Vec<(String, String)>) {
        let mut start = 0;
        let mut rows: Vec<GridRow> = Vec::new();
        for line in text.lines() {
            let mut cells = Vec::new();
            for word in line.split(' ') {
                let span = start..start + word.len();
                start = span.end + 1;
                cells.push(Cell { extent: span.clone(), span, content: Vec::new(), place: CellPlace::ONE });
            }
            rows.push(GridRow { span: 0..0, cells });
        }
        let mut errors = Vec::new();
        merge(&mut rows, headers, text, &mut errors);
        let errors = errors.into_iter().map(|d| (format!("{:?}", d.span), d.message)).collect();
        (Grid { columns: rows[0].cells.len(), headers, rows, omitted: Vec::new() }, errors)
    }

    /// Each cell as its size, or as the place of the one it joined.
    fn places(grid: &Grid) -> String {
        let place = |c: &Cell| match c.place {
            CellPlace::Own { columns, rows } => format!("{columns}x{rows}"),
            CellPlace::Joined { row, column } => format!("{row},{column}"),
        };
        grid.rows.iter().map(|r| r.cells.iter().map(place).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn cells_merge_across_down_and_in_rectangles() {
        let (rows, errors) = grid("a b < c <\n^ d e f g\nh i < j k\nl ^ < m n", 2);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(places(&rows), "1x2 2x1 0,1 2x1 0,3\n0,0 1x1 1x1 1x1 1x1\n1x1 2x2 2,1 1x1 1x1\n1x1 2,1 2,1 1x1 1x1");
        // The inside of a rectangle is written either way.
        assert_eq!(places(&grid("a <\n^ ^", 0).0), places(&grid("a <\n^ <", 0).0));
        assert_eq!(places(&grid("a b\n^ ^", 0).0), "1x2 1x2\n0,0 0,1");
    }

    #[test]
    fn a_cell_that_cant_merge_is_text_and_an_error_once() {
        for (text, headers, want) in [
            ("< a", 1, vec![("0..1", "no cell on its left to join")]),
            ("a ^", 1, vec![("2..3", "no cell above to join")]),
            ("a b\n^ c", 1, vec![("4..5", "a header cell can't join a row's")]),
            ("a <\n^ b", 0, vec![("2..3", "these merged cells don't form a rectangle")]),
            ("a < <\n^ ^ b", 0, vec![("2..3", "these merged cells don't form a rectangle")]),
        ] {
            let (rows, errors) = grid(text, headers);
            let errors: Vec<_> = errors.iter().map(|(s, m)| (s.as_str(), m.as_str())).collect();
            assert_eq!(errors, want, "{text}");
            assert!(rows.cells().all(|c| c.place == CellPlace::ONE), "{text}: {}", places(&rows));
            assert!(rows.check());
        }
        // What isn't merged with it is.
        assert_eq!(places(&grid("a < b\n^ c ^", 0).0), "1x1 1x1 1x2\n1x1 1x1 0,2");
    }

    #[test]
    fn random_grids_always_hold() {
        let mut seed = 7_u64;
        let mut pick = |n: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) % n
        };
        let mut merged = 0;
        for _ in 0..20_000 {
            let (rows, columns) = (1 + pick(5), 1 + pick(5));
            let cell = |n: u64| ["x", "<", "^", "x"][n as usize];
            let row =
                |pick: &mut dyn FnMut(u64) -> u64| (0..columns).map(|_| cell(pick(4))).collect::<Vec<_>>().join(" ");
            let text = (0..rows).map(|_| row(&mut pick)).collect::<Vec<_>>().join("\n");
            let headers = pick(rows + 1) as usize;
            let (grid, errors) = grid(&text, headers);
            assert!(grid.check(), "{text}\n{}", places(&grid));
            merged += usize::from(errors.is_empty() && text.contains(['<', '^']));
        }
        assert!(merged > 500, "{merged}");
    }

    #[test]
    fn a_grid_whose_merges_dont_hold_is_refused() {
        let (rows, _) = grid("a < b\n^ < c\nd e f", 0);
        assert!(rows.check());
        let own = |columns, rows| CellPlace::Own { columns, rows };
        for (r, c, place) in [
            (0, 0, own(0, 1)),
            (0, 0, own(1, 0)),
            (0, 0, own(1, 2)),
            (0, 0, own(3, 2)),
            (0, 0, own(2, 4)),
            (0, 0, own(usize::MAX, 2)),
            (0, 0, own(2, usize::MAX)),
            (0, 1, CellPlace::ONE),
            (0, 1, CellPlace::Joined { row: 0, column: 1 }),
            (2, 2, CellPlace::Joined { row: 1, column: 2 }),
            (2, 2, CellPlace::Joined { row: 9, column: 9 }),
        ] {
            let mut bad = rows.clone();
            bad.rows[r].cells[c].place = place;
            assert!(!bad.check(), "{r},{c}: {place:?}");
        }
        assert!(!Grid { headers: 1, ..rows.clone() }.check(), "over the header's end");
        assert!(!Grid { headers: 4, ..rows.clone() }.check() && !Grid { columns: 2, ..rows.clone() }.check());
        assert!(!Grid { columns: 1, ..Grid::default() }.check() && !Grid { columns: 0, ..rows }.check());
    }
}
