//! Tables that draw a data file: which of its columns, how they align, and
//! what is wrong with the file for the table. The editor and the PDF both
//! draw what [`resolve`] makes, so they show the same. The first of the
//! file's rows is the table's header, and its cells are text as it is.
//!
//! What a table's source alone shows is checked by rinc; a problem with the
//! file is reported at its path, and one with a column at its name.

use rinc::Diagnostic;
use rinc::ast::{Align, Table, TableFile};

use crate::charts::{Drawing, Drawn};
use crate::csv::limits::{MAX_DOCUMENT_CELLS, MAX_DOCUMENT_TEXT, MAX_TABLE_CELLS};
use crate::csv::{self, Snapshot, Unread, thousands};

/// What a table draws from its file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cost {
    pub cells: usize,
    /// The bytes of the cells' text.
    pub text: usize,
}

/// What a document's tables may still draw from files, spent in the
/// document's order. The editor and the export both keep one, so they
/// refuse the same tables.
#[derive(Clone, Debug, PartialEq)]
pub struct Budget(Cost);

impl Default for Budget {
    fn default() -> Budget {
        Budget(Cost { cells: MAX_DOCUMENT_CELLS, text: MAX_DOCUMENT_TEXT })
    }
}

impl Budget {
    /// Takes the `cost` of the table drawing `file`; or says what it
    /// doesn't fit in, and takes nothing: a later one may still fit.
    pub fn take(&mut self, file: &TableFile, cost: Cost) -> Result<(), Diagnostic> {
        let Budget(left) = self;
        let what = if cost.cells > left.cells {
            format!("{} cells", thousands(MAX_DOCUMENT_CELLS))
        } else if cost.text > left.text {
            "1 MiB of text".to_owned()
        } else {
            left.cells -= cost.cells;
            left.text -= cost.text;
            return Ok(());
        };
        let message = format!("`{}` doesn't fit in the {what} a document's tables may draw from files", file.path);
        Err(Diagnostic::error(file.path_span.clone(), message).help(FEWER))
    }
}

/// How to draw less, for help.
const FEWER: &str = "draw fewer of its columns, `columns=[\"name\"]`, or a smaller file";

/// A file's table, ready to draw: a view, holding no copy of its cells.
#[derive(Debug)]
pub struct Resolved<'a> {
    data: &'a csv::Table,
    /// The file's column drawn as each of the table's.
    picked: Vec<usize>,
    aligns: Vec<Align>,
}

impl<'a> Resolved<'a> {
    /// How each column aligns.
    pub fn aligns(&self) -> &[Align] {
        &self.aligns
    }

    /// What it draws, in all.
    pub fn cost(&self) -> Cost {
        let cells = self.picked.len() * (self.data.rows() + 1);
        Cost { cells, text: self.rows().flatten().map(str::len).sum() }
    }

    /// The rows, each its cells' text: the header, then the others.
    pub fn rows(&self) -> impl Iterator<Item = impl Iterator<Item = &'a str>> {
        let data = self.data;
        let header = std::iter::once(None);
        header.chain((0..data.rows()).map(Some)).map(move |row| {
            self.picked.iter().map(move |&column| match row {
                None => data.header(column),
                Some(row) => data.cell(row, column),
            })
        })
    }
}

/// The table `t` draws from `data`, its `file` as read, with what to warn
/// of; or what is wrong with the file for it. Nothing more is said of a
/// table whose source names no column, which rinc reports.
pub fn resolve<'a>(
    t: &Table,
    file: &TableFile,
    data: &'a Result<csv::Table, Unread>,
) -> Result<(Resolved<'a>, Vec<Diagnostic>), Vec<Diagnostic>> {
    let at_path = |message: String| Diagnostic::error(file.path_span.clone(), message);
    let data = data.as_ref().map_err(|why| vec![why.diagnostic(&file.path, file.path_span.clone())])?;
    let picked = match &file.columns {
        None => (0..data.columns()).collect(),
        Some(names) => {
            let mut errors = Vec::new();
            let found = names.iter().filter_map(|n| data.find(n, &file.path).map_err(|d| errors.push(d)).ok());
            let picked: Vec<usize> = found.collect();
            if !errors.is_empty() || picked.is_empty() {
                return Err(errors);
            }
            picked
        }
    };
    let mut aligns = t.aligns.clone();
    // With `columns`, rinc has checked it.
    if let (None, Some(at)) = (&file.columns, &t.align_span)
        && let Some(d) = rinc::tables::misaligned(&aligns, data.columns(), at)
    {
        return Err(vec![if data.may_be_split_otherwise() { d.help(csv::COMMAS) } else { d }]);
    }
    aligns.resize(picked.len(), Align::default());
    let cells = picked.len() * (data.rows() + 1);
    if cells > MAX_TABLE_CELLS {
        let (cells, most) = (thousands(cells), thousands(MAX_TABLE_CELLS));
        let d = at_path(format!("`{}` makes a table of {cells} cells, and a table draws at most {most}", file.path));
        return Err(vec![d.help(FEWER)]);
    }
    let mut warnings = Vec::new();
    if data.rows() == 0 {
        let message = format!("`{}` has no rows after its header", file.path);
        warnings.push(Diagnostic::warning(file.path_span.clone(), message));
    }
    Ok((Resolved { data, picked, aligns }, warnings))
}

/// The rows `t` draws from `data`, its `file` as read, as the editor shows
/// them, with what to warn of; or what is wrong with the file.
pub fn html(t: &Table, file: &TableFile, data: &Result<csv::Table, Unread>) -> Drawn {
    resolve(t, file, data).map(|(table, warnings)| Drawing {
        html: crate::html::data_table(&table),
        warnings,
        cost: table.cost(),
        columns: table.rows().next().into_iter().flatten().map(str::to_owned).collect(),
    })
}

/// The lines of a cell's `text`, to go between line breaks. As a break
/// starts a line but is none, one more is there for the text's last line if
/// that is blank.
pub(crate) fn lines(text: &str) -> impl Iterator<Item = &str> {
    let last = text.ends_with('\n').then_some("");
    text.split('\n').map(|line| line.strip_suffix('\r').unwrap_or(line)).chain(last)
}

/// Whether a cell `t` draws from its file in `data` has `c` in it.
pub(crate) fn has(t: &Table, data: &Snapshot, c: char) -> bool {
    let Some((file, source)) = t.file().and_then(|f| Some((f, data.get(&f.path)?))) else { return false };
    resolve(t, file, &source.table).is_ok_and(|(table, _)| table.rows().flatten().any(|cell| cell.contains(c)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rinc::ast::BlockKind;

    /// What the table `@table("a.csv"args)` draws from `csv`, a row a line
    /// and its cells between `|`, and what is said of it, each with its
    /// source.
    fn drawn(args: &str, csv: &str) -> (Option<String>, Vec<(String, String)>) {
        let src = format!("@table(\"a.csv\"{args})");
        let a = rinc::analyze(src.as_str());
        let BlockKind::Table(t) = &a.document().blocks[0].kind else { panic!("{src}") };
        let data = csv::parse(csv.as_bytes()).map_err(Unread::Malformed);
        let said = |ds: Vec<Diagnostic>| ds.into_iter().map(|d| (src[d.span].to_owned(), d.message)).collect();
        match resolve(t, t.file().unwrap(), &data) {
            Ok((table, warnings)) => {
                let rows: Vec<String> = table.rows().map(|r| r.collect::<Vec<_>>().join("|")).collect();
                (Some(rows.join("\n")), said(warnings))
            }
            Err(errors) => (None, said(errors)),
        }
    }

    const TOOLS: &str = "tool,time,time,\nours,1,2,x\ntheirs,3,4,y\n";

    #[test]
    fn a_file_gives_its_columns_or_those_named_in_their_order() {
        let text = |args, csv| drawn(args, csv).0.unwrap();
        assert_eq!(text("", TOOLS), "tool|time|time|\nours|1|2|x\ntheirs|3|4|y");
        assert_eq!(text(", columns=[\"b\", \"a\"]", "a,b,c\n1,2,3\n"), "b|a\n2|1");
        // Text as it is: no markup and no merged cells.
        assert_eq!(text("", "a,b\n<,^\n**x**,\"1\n2\"\n"), "a|b\n<|^\n**x**|1\n2");
    }

    #[test]
    fn columns_the_file_hasnt_once_are_errors_at_their_names() {
        let wrong = |args, csv| drawn(args, csv).1;
        let one = |at: &str, message: &str| vec![(at.to_owned(), message.to_owned())];
        assert_eq!(wrong(", columns=[\"tool\", \"Time\"]", TOOLS), one("\"Time\"", "`a.csv` has no column `Time`"));
        assert_eq!(wrong(", columns=[\"time\"]", TOOLS), one("\"time\"", "`a.csv` has two columns `time`"));
        assert_eq!(drawn(", columns=[]", TOOLS), (None, vec![]), "rinc says what is wrong");
        assert_eq!(wrong("", ""), one("\"a.csv\"", "in `a.csv`, the file is empty: its first row names the columns"));
    }

    #[test]
    fn alignments_are_as_many_as_the_files_columns_unless_it_names_them() {
        let aligns = |args: &str, csv: &str| {
            let a = rinc::analyze(format!("@table(\"a.csv\"{args})"));
            let BlockKind::Table(t) = &a.document().blocks[0].kind else { unreachable!() };
            let data = csv::parse(csv.as_bytes()).map_err(Unread::Malformed);
            resolve(t, t.file().unwrap(), &data).map(|(r, _)| r.aligns().to_vec())
        };
        use Align::{Center, Left, Right};
        assert_eq!(aligns("", "a,b\n"), Ok(vec![Left, Left]));
        assert_eq!(aligns(", align=[right, center]", "a,b\n"), Ok(vec![Right, Center]));
        assert_eq!(aligns(", columns=[\"b\"], align=[right]", "a,b\n"), Ok(vec![Right]));
        let wrong = aligns(", align=[right]", "a,b\n").unwrap_err();
        assert_eq!(wrong[0].message, "`align` has 1 entry; the table has 2 columns");
        // A file separated otherwise reads as one column.
        let wrong = aligns(", align=[left, right]", "a;b\n1;2\n").unwrap_err();
        assert_eq!(wrong[0].help.as_deref(), Some(csv::COMMAS));
        let wrong = aligns(", columns=[\"a\"]", "a\tb\n1\t2\n").unwrap_err();
        assert_eq!(wrong[0].help.as_deref(), Some(csv::COMMAS));
        let wrong = aligns(", columns=[\"a\"]", "a;b,c\n1,2\n").unwrap_err();
        assert_eq!(wrong[0].help.as_deref(), Some("its header names `a;b`, `c`"));
    }

    #[test]
    fn a_table_of_only_a_header_is_drawn_with_a_warning() {
        let warning = ("\"a.csv\"".to_owned(), "`a.csv` has no rows after its header".to_owned());
        assert_eq!(drawn("", "a,b\n"), (Some("a|b".to_owned()), vec![warning]));
    }

    #[test]
    fn a_budget_is_spent_in_order_and_what_doesnt_fit_takes_none() {
        let a = rinc::analyze("@table(\"a.csv\")");
        let BlockKind::Table(t) = &a.document().blocks[0].kind else { unreachable!() };
        let mut budget = Budget::default();
        let mut take = |cells, text| budget.take(t.file().unwrap(), Cost { cells, text }).map_err(|d| d.message);
        let wrong = |what| Err(format!("`a.csv` doesn't fit in the {what} a document's tables may draw from files"));
        assert_eq!(take(60_000, 1000), Ok(()));
        assert_eq!(take(40_001, 0), wrong("100,000 cells"));
        assert_eq!(take(1, (1 << 20) - 999), wrong("1 MiB of text"));
        assert_eq!(take(40_000, (1 << 20) - 1000), Ok(()));
        assert_eq!(take(0, 0), Ok(()));
        assert_eq!(take(1, 0), wrong("100,000 cells"));
    }

    #[test]
    fn a_tables_cost_is_the_cells_it_draws_and_their_text() {
        let a = rinc::analyze("@table(\"a.csv\", columns=[\"b\"])");
        let BlockKind::Table(t) = &a.document().blocks[0].kind else { unreachable!() };
        let data = csv::parse("a,b\nlong text,é\n,xyz\n".as_bytes()).map_err(Unread::Malformed);
        assert_eq!(html(t, t.file().unwrap(), &data).unwrap().cost, Cost { cells: 3, text: 6 });
    }

    #[test]
    fn a_table_draws_so_many_cells() {
        // 200 rows of 100, the header's among them.
        let csv = |rows: usize| format!("{}\n", vec!["1"; 100].join(",")).repeat(rows);
        assert_eq!(drawn("", &csv(200)).1, []);
        let message = "`a.csv` makes a table of 20,100 cells, and a table draws at most 20,000";
        assert_eq!(drawn("", &csv(201)), (None, vec![("\"a.csv\"".to_owned(), message.to_owned())]));
        // Those it leaves out don't count.
        let named = csv(201).replacen('1', "one", 1);
        assert_eq!(drawn(", columns=[\"one\"]", &named).1, []);
    }
}
