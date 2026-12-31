//! CSV files as rinee reads them (RFC 4180): fields between commas, `"…"`
//! quoting a field with `""` for a quote, lines ending in LF or CRLF,
//! UTF-8 with any byte order mark first skipped, and a header naming the
//! columns, with every row as many fields as it has.
//!
//! The limits are checked as the file is read, so a file past one is never
//! held whole: no more than [`MAX_COLUMNS`] fields of a row, nor more than
//! [`MAX_ROWS`] rows. A file may have no rows after its header: what draws
//! it says whether it needs some.

pub mod limits;
mod snapshot;

pub use snapshot::{Snapshot, Source, Unread, name, paths};

use limits::{MAX_BYTES, MAX_COLUMNS, MAX_ROWS};
use rinc::Diagnostic;
use rinc::ast::Quoted;

/// A file's header and rows, every row as long as the header. Held as one
/// text and where each cell ends in it, so a table takes at most 4 bytes
/// for each byte of its file, however many cells it has.
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    /// The cells' text, one after another: the header's, then each row's.
    text: String,
    /// Where each cell ends in `text`; it starts where the one before ends.
    ends: Vec<u32>,
    columns: usize,
}

/// The help when a file may not have the columns its writer thinks.
pub const COMMAS: &str = "rinee reads commas between columns, and this file's header has none";

/// Why a name isn't that of one column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoColumn {
    Missing,
    /// Several columns have it.
    Repeated,
}

impl Table {
    pub fn columns(&self) -> usize {
        self.columns
    }

    /// How many rows follow the header.
    pub fn rows(&self) -> usize {
        self.ends.len() / self.columns - 1
    }

    /// The name of `column`.
    pub fn header(&self, column: usize) -> &str {
        self.text_of(0, column)
    }

    /// The cell in `column` of `row`, counting from the first after the
    /// header.
    pub fn cell(&self, row: usize, column: usize) -> &str {
        self.text_of(row + 1, column)
    }

    fn text_of(&self, record: usize, column: usize) -> &str {
        assert!(column < self.columns, "column {column} of {}", self.columns);
        let i = record * self.columns + column;
        let start = i.checked_sub(1).map_or(0, |before| self.ends[before] as usize);
        &self.text[start..self.ends[i] as usize]
    }

    /// The index of the column `name` names: the one whose header is
    /// exactly that.
    pub fn column(&self, name: &str) -> Result<usize, NoColumn> {
        let mut found = (0..self.columns).filter(|&c| self.header(c) == name);
        match (found.next(), found.next()) {
            (Some(i), None) => Ok(i),
            (Some(_), Some(_)) => Err(NoColumn::Repeated),
            (None, _) => Err(NoColumn::Missing),
        }
    }

    /// The index of the column `name` names in this table, the file
    /// `path`'s; or what is wrong with it, at the name.
    pub fn find(&self, name: &Quoted, path: &str) -> Result<usize, Diagnostic> {
        let column = &name.value;
        self.column(column).map_err(|why| match why {
            NoColumn::Repeated => Diagnostic::error(name.span.clone(), format!("`{path}` has two columns `{column}`"))
                .help("name each column once in the file's header"),
            NoColumn::Missing => {
                let mut names: Vec<String> =
                    (0..self.columns.min(8)).map(|c| format!("`{}`", shortened(self.header(c)))).collect();
                if self.columns > 8 {
                    names.push("…".to_owned());
                }
                let d = Diagnostic::error(name.span.clone(), format!("`{path}` has no column `{column}`"));
                match self.may_be_split_otherwise() {
                    true => d.help(COMMAS),
                    false => d.help(format!("its header names {}", names.join(", "))),
                }
            }
        })
    }

    /// Whether the file may separate its columns by something else than
    /// commas: it has one, whose name holds a `;` or a tab.
    pub fn may_be_split_otherwise(&self) -> bool {
        self.columns == 1 && self.header(0).contains([';', '\t'])
    }
}

/// `bytes` as a table; or what is wrong with them, in words that follow
/// "in `file.csv`, " and name the row, counting the header as row 1.
pub fn parse(bytes: &[u8]) -> Result<Table, String> {
    if bytes.len() > MAX_BYTES {
        return Err("the file is larger than 4 MiB, the most rinee reads".to_owned());
    }
    let text = std::str::from_utf8(bytes).map_err(|e| format!("byte {} isn't UTF-8 text", e.valid_up_to() + 1))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    // No longer than the file: a quoted field only loses its quotes.
    let cells = Table { text: String::with_capacity(text.len()), ends: Vec::new(), columns: 0 };
    let mut records = Records { text, at: 0, row: 0, cells };
    let Some(columns) = records.next(MAX_COLUMNS)? else {
        return Err("the file is empty: its first row names the columns".to_owned());
    };
    while let Some(n) = records.next(columns)? {
        if records.row - 1 > MAX_ROWS {
            return Err(format!("there are more than {} rows, the most rinee reads", thousands(MAX_ROWS)));
        }
        if n != columns {
            return Err(format!("row {} has {n} {}; the header has {columns}", records.row, fields(n)));
        }
    }
    let mut table = Table { columns, ..records.cells };
    table.text.shrink_to_fit();
    table.ends.shrink_to_fit();
    Ok(table)
}

/// The number a cell holds, or `None` if it is empty: an optional sign,
/// digits with an optional fraction after a `.`, and an optional exponent.
/// Any other text is an error, and so is a number too large for a float;
/// one too small to tell from 0 is 0.
pub fn number(cell: &str) -> Result<Option<f64>, NotANumber> {
    if cell.is_empty() {
        return Ok(None);
    }
    if !written_as_number(cell.as_bytes()) {
        return Err(NotANumber::Text);
    }
    match cell.parse::<f64>() {
        Ok(v) if v.is_finite() => Ok(Some(v)),
        _ => Err(NotANumber::TooLarge),
    }
}

/// Why a cell isn't a number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotANumber {
    Text,
    /// Written as one, but past the largest float.
    TooLarge,
}

fn written_as_number(b: &[u8]) -> bool {
    let digits = |from: usize| b[from..].iter().take_while(|c| c.is_ascii_digit()).count();
    let mut i = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    let whole = digits(i);
    i += whole;
    let mut fraction = 0;
    if b.get(i) == Some(&b'.') {
        fraction = digits(i + 1);
        i += 1 + fraction;
    }
    if whole + fraction == 0 {
        return false;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1;
        i += usize::from(matches!(b.get(i), Some(b'+' | b'-')));
        let exponent = digits(i);
        if exponent == 0 {
            return false;
        }
        i += exponent;
    }
    i == b.len()
}

/// The records of a file's text, read one at a time into `cells`.
struct Records<'a> {
    text: &'a str,
    /// The byte the next record starts at.
    at: usize,
    /// The last record read, counting from 1.
    row: usize,
    /// The cells read, whose number of columns isn't known yet.
    cells: Table,
}

impl Records<'_> {
    /// Reads the next record, of at most `most` fields: how many it has,
    /// or `None` past the last.
    fn next(&mut self, most: usize) -> Result<Option<usize>, String> {
        let (text, b) = (self.text, self.text.as_bytes());
        if self.at >= b.len() {
            return Ok(None);
        }
        self.row += 1;
        let row = self.row;
        let mut fields = 0;
        loop {
            if b[self.at..].first() == Some(&b'"') {
                // Quoted: up to the quote not doubled.
                let mut at = self.at + 1;
                loop {
                    let Some(q) = text[at..].find('"').map(|q| at + q) else {
                        return Err(format!("row {row} has a quoted field that isn't closed"));
                    };
                    self.cells.text.push_str(&text[at..q]);
                    if b.get(q + 1) == Some(&b'"') {
                        self.cells.text.push('"');
                        at = q + 2;
                    } else {
                        at = q + 1;
                        break;
                    }
                }
                self.at = at;
            } else {
                let end = b[self.at..]
                    .iter()
                    .position(|c| matches!(c, b',' | b'\r' | b'\n'))
                    .map_or(b.len(), |e| self.at + e);
                let field = &text[self.at..end];
                if field.contains('"') {
                    return Err(format!(
                        "row {row} has a quote in a field that isn't quoted; quote the field and double the quote"
                    ));
                }
                self.cells.text.push_str(field);
                self.at = end;
            }
            if fields == most {
                return Err(if row == 1 {
                    format!("there are more than {MAX_COLUMNS} columns, the most rinee reads")
                } else {
                    format!("row {row} has more fields than the header's {most}")
                });
            }
            fields += 1;
            let end = u32::try_from(self.cells.text.len()).expect("no longer than MAX_BYTES");
            self.cells.ends.push(end);
            match b.get(self.at) {
                Some(b',') => self.at += 1,
                Some(b'\n') => {
                    self.at += 1;
                    break;
                }
                Some(b'\r') if b.get(self.at + 1) == Some(&b'\n') => {
                    self.at += 2;
                    break;
                }
                None => break,
                Some(b'\r') => return Err(format!("row {row} ends in a carriage return without a line feed")),
                Some(_) => return Err(format!("row {row} has text after a quoted field's closing quote")),
            }
        }
        Ok(Some(fields))
    }
}

/// A cell as an error quotes it: cut short if long.
pub(crate) fn shortened(text: &str) -> String {
    const MOST: usize = 24;
    match text.char_indices().nth(MOST) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_owned(),
    }
}

fn fields(n: usize) -> &'static str {
    if n == 1 { "field" } else { "fields" }
}

/// `n` with a comma between thousands, as limits are written.
pub(crate) fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(text: &str) -> Table {
        parse(text.as_bytes()).unwrap()
    }

    fn error(text: &str) -> String {
        parse(text.as_bytes()).unwrap_err()
    }

    fn header(t: &Table) -> Vec<&str> {
        (0..t.columns()).map(|c| t.header(c)).collect()
    }

    fn rows(t: &Table) -> Vec<Vec<&str>> {
        (0..t.rows()).map(|r| (0..t.columns()).map(|c| t.cell(r, c)).collect()).collect()
    }

    #[test]
    fn reads_a_header_and_rows() {
        let t = table("month,revenue\nJan,10\nFeb,12.5\n");
        assert_eq!(header(&t), ["month", "revenue"]);
        assert_eq!(rows(&t), [["Jan", "10"], ["Feb", "12.5"]]);
        // The last line break is optional; CRLF is a line's end too.
        assert_eq!(table("a,b\r\n1,2"), table("a,b\n1,2\n"));
        // Empty fields are fields.
        assert_eq!(rows(&table("a,b,c\n,,\n")), [["", "", ""]]);
    }

    #[test]
    fn quoted_fields_hold_commas_quotes_and_line_breaks() {
        let t = table("name,note\n\"Smith, J.\",\"said \"\"hi\"\"\nand left\"\n\"\",x\n");
        assert_eq!(rows(&t), [["Smith, J.", "said \"hi\"\nand left"], ["", "x"]]);
    }

    #[test]
    fn a_file_of_a_header_alone_is_a_table_without_rows() {
        let t = table("a,b\n");
        assert_eq!((header(&t), t.rows()), (vec!["a", "b"], 0));
    }

    #[test]
    fn a_column_is_found_by_its_exact_name_once() {
        let t = table("month,Month,v,v,\n1,2,3,4,5\n");
        assert_eq!((t.column("month"), t.column("Month"), t.column("")), (Ok(0), Ok(1), Ok(4)));
        assert_eq!(t.column("month "), Err(NoColumn::Missing));
        assert_eq!(t.column("v"), Err(NoColumn::Repeated));
    }

    #[test]
    fn utf8_with_its_byte_order_mark_skipped() {
        assert_eq!(header(&table("\u{feff}tháng,giá\nMột,1\n")), ["tháng", "giá"]);
        assert_eq!(parse(b"a\n\xff\n").unwrap_err(), "byte 3 isn't UTF-8 text");
    }

    #[test]
    fn malformed_files_say_where() {
        assert_eq!(error(""), "the file is empty: its first row names the columns");
        assert_eq!(error("\u{feff}"), "the file is empty: its first row names the columns");
        assert_eq!(error("a,b\n1,2\n3\n"), "row 3 has 1 field; the header has 2");
        assert_eq!(error("a,b\n1,2\n3,4,5\n"), "row 3 has more fields than the header's 2");
        // A blank line is a row of one empty field.
        assert_eq!(error("a,b\n1,2\n\n"), "row 3 has 1 field; the header has 2");
        assert_eq!(error("a\n\"x\n"), "row 2 has a quoted field that isn't closed");
        assert_eq!(error("a\n\"x\"y\n"), "row 2 has text after a quoted field's closing quote");
        assert!(error("a\nx\"y\n").starts_with("row 2 has a quote in a field that isn't quoted"));
        assert_eq!(error("a\nx\ry\n"), "row 2 ends in a carriage return without a line feed");
    }

    /// What a table holds is bounded by its file: every cell but the last
    /// has a separator in it, so its text and its cells' ends, 4 bytes
    /// each, are at most 4 bytes for each of the file's.
    #[test]
    fn a_table_takes_at_most_four_times_its_file() {
        let wide = |cell: &str| format!("{}\n", vec![cell; MAX_COLUMNS].join(","));
        for cell in ["", "\"\"", "x", "\"a \"\"b\"\" c\"", "日本語", "a longer cell, quoted"] {
            let line = wide(&if cell.contains(',') { format!("\"{cell}\"") } else { cell.to_owned() });
            let file = line.repeat(500);
            let t = table(&file);
            let held = t.text.capacity() + t.ends.capacity() * size_of::<u32>();
            assert!(held <= 4 * (file.len() + 1), "{cell}: {held} for {}", file.len());
            assert_eq!((t.rows(), t.columns()), (499, MAX_COLUMNS));
        }
    }

    #[test]
    fn limits_are_checked_while_reading() {
        let wide = vec!["c"; MAX_COLUMNS + 1].join(",");
        assert_eq!(error(&wide), "there are more than 256 columns, the most rinee reads");
        let widest = vec!["c"; MAX_COLUMNS].join(",");
        assert_eq!(table(&format!("{widest}\n{widest}\n")).columns(), MAX_COLUMNS);
        let long = |rows| format!("a\n{}", "1\n".repeat(rows));
        assert_eq!(table(&long(MAX_ROWS)).rows(), MAX_ROWS);
        assert_eq!(error(&long(MAX_ROWS + 1)), "there are more than 10,000 rows, the most rinee reads");
        let large = vec![b'a'; MAX_BYTES + 1];
        assert_eq!(parse(&large).unwrap_err(), "the file is larger than 4 MiB, the most rinee reads");
    }

    #[test]
    fn numbers_are_decimal_with_an_optional_exponent() {
        for (cell, v) in [
            ("12", 12.0),
            ("-12.5", -12.5),
            ("+3", 3.0),
            (".5", 0.5),
            ("12.", 12.0),
            ("1e6", 1e6),
            ("2.5E-3", 2.5e-3),
            ("-0", 0.0),
            ("1e-400", 0.0),
        ] {
            assert_eq!(number(cell), Ok(Some(v)), "{cell}");
        }
        assert_eq!(number(""), Ok(None), "missing");
        for cell in
            [" 1", "1 ", "1,000", "12,5", "1_000", "inf", "NaN", "0x1f", ".", "-", "e5", "1e", "1e+", "1.2.3", "€5"]
        {
            assert_eq!(number(cell), Err(NotANumber::Text), "{cell}");
        }
        assert_eq!(number("1e400"), Err(NotANumber::TooLarge));
        assert_eq!(number("-1e400"), Err(NotANumber::TooLarge));
        assert_eq!(number("1.7976931348623157e308"), Ok(Some(f64::MAX)));
        assert_eq!(number("5e-324"), Ok(Some(5e-324)));
    }

    #[test]
    fn limits_are_written_with_thousands() {
        assert_eq!(
            (thousands(64), thousands(10_000), thousands(1_234_567)),
            ("64".into(), "10,000".into(), "1,234,567".into())
        );
    }
}
