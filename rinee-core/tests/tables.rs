//! Tables read back from the PDFs exported: that nothing in them is lost,
//! drawn twice or outside the page's margins.

mod read;

use std::collections::{HashMap, HashSet};

use read::Page;
use rinee_core::csv::Unread;
use rinee_core::pdf::{PdfResources, to_pdf, to_pdf_with};
use rinpdf::doc::{Align, Block, Cell, Class, Document, Formula, Inline, Math, Table, Variant};

/// The column and the lines' room of an A4 page, in points.
const COLUMN: (f32, f32) = (62.36, 595.28 - 62.36);
const LINES: (f32, f32) = (68.03, 841.89 - 68.03);

/// The bytes of every data file.
struct Data(String);
impl PdfResources for Data {
    fn data(&self, _: &str, _: usize) -> Result<Vec<u8>, Unread> {
        Ok(self.0.clone().into_bytes())
    }
}

fn export(src: &str) -> Vec<Page> {
    export_with(src, "")
}

/// The pages of `src`, every data file it draws holding `data`.
fn export_with(src: &str, data: &str) -> Vec<Page> {
    let exported = to_pdf_with(&rinc::analyze(src), &Data(data.to_owned())).unwrap_or_else(|e| panic!("{e:?}"));
    assert!(exported.warnings.is_empty(), "{:?}", exported.warnings);
    let pages = read::pages(&exported.pdf);
    for (n, page) in pages.iter().enumerate() {
        inside(page, n + 1);
    }
    pages
}

/// Checks that all `page` draws, but its number, is within the margins.
fn inside(page: &Page, number: usize) {
    let within = |x: (f32, f32), y: f32, what: &dyn std::fmt::Debug| {
        assert!(x.0 >= COLUMN.0 - 0.1 && x.1 <= COLUMN.1 + 0.1, "page {number}: {what:?} is out of the column");
        assert!(y >= LINES.0 - 0.1 && y <= LINES.1 + 0.1, "page {number}: {what:?} is off the lines' room");
    };
    for s in page.shown.iter().filter(|s| s.y > 40.0 || s.text != number.to_string()) {
        within(s.x, s.y, s);
    }
    for r in page.rules.iter().chain(&page.boxes) {
        within(r.x, r.y, r);
    }
}

/// All the text of `pages`, without spaces and page numbers.
fn text(pages: &[Page]) -> String {
    let shown = pages.iter().flat_map(|p| p.shown.iter().filter(|s| s.y > 40.0));
    shown.flat_map(|s| s.text.chars()).filter(|c| !c.is_whitespace()).collect()
}

/// A table of `cells`, `columns` a row, under a header `H0; H1…`.
fn table(columns: usize, cells: &[String]) -> String {
    let header: Vec<String> = (0..columns).map(|c| format!("H{c}")).collect();
    let rows: String = cells.chunks(columns).map(|r| format!("@row({})\n", r.join("; "))).collect();
    format!("@table()\n@header({})\n{rows}@end(table)\n", header.join("; "))
}

#[test]
fn a_word_wider_than_its_column_breaks_within_it() {
    let word: String = ('a'..='z').cycle().take(120).collect();
    let pages = export(&table(3, &["one".into(), word.clone(), "two".into()]));
    assert!(text(&pages).replace("one", "").replace("two", "").contains(&word), "{}", text(&pages));
}

#[test]
fn columns_take_the_width_their_content_needs() {
    let long = "a sentence of quite a few words that has to share the line";
    let pages = export(&table(3, &["7".into(), long.into(), "42".into()]));
    let at = |t: &str| pages[0].shown.iter().find(|s| s.text.starts_with(t)).unwrap();
    assert_eq!(at("7").y, at("42").y);
    // On one line, which thirds of the column wouldn't hold.
    assert!(pages[0].shown.iter().filter(|s| long.contains(s.text.trim())).all(|s| s.y == at("7").y));
}

#[test]
fn many_narrow_columns_fit_until_they_cant() {
    let numbers = |n: usize| (0..n).map(|i| (1000 + i).to_string()).collect::<Vec<_>>();
    let pages = export(&table(15, &numbers(15)));
    assert!(text(&pages).ends_with(&numbers(15).concat()));
    let src = format!("Text.\n\n{}", table(40, &numbers(40)));
    let errors = to_pdf(&rinc::analyze(src.as_str())).unwrap_err();
    let [d] = &errors[..] else { panic!("{errors:?}") };
    assert!(d.message.starts_with("the columns need ") && d.message.ends_with(" pt; the page has 470 pt"), "{d:?}");
    assert!(&src[d.span.clone()] == "@table()", "{d:?}");
}

/// What a reader sees as one character is never torn, whatever makes it.
#[test]
fn words_break_between_whole_characters() {
    // Accents of their own code points, and Vietnamese letters with two.
    let accented = "e\u{301}o\u{302}\u{301}u\u{31b}\u{323}".repeat(40);
    let han = "表格里的汉字没有空格也要换行".repeat(6);
    let pages = export(&table(4, &[accented.clone(), han.clone(), "x".repeat(90), "right".into()]));
    let all = text(&pages);
    assert_eq!(all.matches('\u{301}').count(), 80);
    for page in &pages {
        assert!(page.shown.iter().all(|s| !s.text.starts_with(['\u{301}', '\u{302}', '\u{31b}', '\u{323}'])));
    }
    assert_eq!(all.matches('汉').count(), 6);
    assert_eq!(all.matches('x').count(), 90);
}

#[test]
fn a_wide_formula_and_a_callout_keep_a_table_in_the_column() {
    let sum = (0..12).map(|i| format!("x_{i}")).collect::<Vec<_>>().join(" + ");
    export(&table(3, &[format!("${sum}$"), "a few words that wrap beside it".into(), "z".repeat(60)]));
    let table = table(3, &["w".repeat(80), "b".into(), "c".into()]);
    export(&format!("@callout(note)\n{table}@end(callout)\n"));
}

/// Words each their own, to be found once each.
fn marked(name: &str, count: usize) -> Vec<String> {
    (0..count).map(|i| format!("{name}{i:04}")).collect()
}

/// Checks that each of `words` is shown once, and those of a cell in order.
fn once_in_order(pages: &[Page], words: &[String]) {
    let all = text(pages);
    let mut last = 0;
    for word in words {
        let found: Vec<usize> = all.match_indices(word.as_str()).map(|(at, _)| at).collect();
        assert_eq!(found.len(), 1, "{word} is shown {} times", found.len());
        assert!(found[0] >= last, "{word} is out of order");
        last = found[0];
    }
}

#[test]
fn a_row_taller_than_a_page_loses_no_text() {
    let (long, other) = (marked("w", 900), marked("v", 500));
    let pages = export(&table(2, &[long.join(" "), other.join(" "), "end".into(), "last".into()]));
    assert!(pages.len() > 2, "{}", pages.len());
    once_in_order(&pages, &long);
    once_in_order(&pages, &other);
    // The row's cells go on side by side.
    let on = |page: &Page, name: &str| page.shown.iter().any(|s| s.text.starts_with(name));
    assert!(on(&pages[1], "w") && on(&pages[1], "v"));
}

#[test]
fn a_row_that_fits_a_page_isnt_broken() {
    let before = "Text.\n\n".repeat(25);
    let row = marked("w", 90);
    let pages = export(&(before + &table(2, &["a".into(), "b".into(), row.join(" "), "c".into()])));
    let on: Vec<usize> = (0..pages.len()).filter(|&p| pages[p].shown.iter().any(|s| s.text.starts_with('w'))).collect();
    assert_eq!(on, [1], "all on the second page");
}

#[test]
fn a_table_doesnt_leave_its_header_alone() {
    for lines in 20..34 {
        let pages = export(&("Text.\n\n".repeat(lines) + &table(1, &["first".into(), "second".into()])));
        let page = |t: &str| pages.iter().position(|p| p.shown.iter().any(|s| s.text == t)).unwrap();
        assert_eq!(page("H0"), page("first"), "after {lines} lines");
    }
}

/// Lines with formulas take the room the formulas need.
#[test]
fn a_tall_formula_in_a_cell_overlaps_no_other_row() {
    let tall = format!("$@mat({})$", (0..5).map(|i| format!("a_{i}")).collect::<Vec<_>>().join("; "));
    let pages = export(&table(1, &["above".into(), tall, "below".into()]));
    let y = |t: &str| pages[0].shown.iter().find(|s| s.text == t).unwrap().y;
    let formula: Vec<f32> = pages[0]
        .shown
        .iter()
        .filter(|s| s.y > 40.0 && s.text.chars().all(|c| "𝑎01234".contains(c)))
        .map(|s| s.y)
        .collect();
    assert!(formula.len() >= 10, "{:?}", pages[0].shown);
    assert!(formula.iter().all(|&f| f < y("above") - 5.0 && f > y("below") + 5.0), "{formula:?}");
}

#[test]
fn a_line_taller_than_a_page_is_an_error_at_its_cell() {
    let tall = format!("$@mat({})$", (0..70).map(|i| i.to_string()).collect::<Vec<_>>().join("; "));
    let src = table(2, &["a".into(), "b".into(), "c".into(), tall.clone()]);
    let errors = to_pdf(&rinc::analyze(src.as_str())).unwrap_err();
    let [d] = &errors[..] else { panic!("{errors:?}") };
    assert_eq!(&src[d.span.clone()], tall);
    assert!(
        d.message.starts_with("a line of this cell is ") && d.message.ends_with(" pt tall; the page has 705 pt"),
        "{d:?}"
    );
}

/// The footnote `n` of a line after `before` others, and `after` others.
fn noted(note: &str, before: usize, after: usize) -> String {
    let text = |lines| "Text.\n\n".repeat(lines);
    format!("{}Cited[^n] here.\n\n{}[^n]: {note}\n", text(before), text(after))
}

/// A footnote that fits a page with the line citing it isn't broken: the two
/// go to the next page if they must.
#[test]
fn a_footnote_that_fits_a_page_is_on_one() {
    let words = marked("n", 500);
    for before in [0, 20, 40] {
        let pages = export(&noted(&words.join(" "), before, 3));
        once_in_order(&pages, &words);
        let on = pages_with(&pages, "Cited")[0];
        assert_eq!(on, usize::from(before > 0), "after {before} lines");
        assert_eq!(counts(&pages, "n")[on], 500, "after {before} lines");
    }
}

/// One that doesn't starts under the line citing it and goes on at the foot
/// of the next pages, the text above it.
#[test]
fn a_footnote_taller_than_a_page_goes_on_at_the_foot_of_the_next() {
    let words = marked("n", 2000);
    for before in [0, 1, 20, 38, 39, 40, 41, 42, 43, 44] {
        let pages = export(&noted(&words.join(" "), before, 60));
        once_in_order(&pages, &words);
        assert_eq!(counts(&pages, "Text.").iter().sum::<usize>(), before + 60, "after {before} lines");
        let (on, notes) = (pages_with(&pages, "Cited")[0], pages_with(&pages, "n"));
        assert_eq!(notes, (on..on + notes.len()).collect::<Vec<_>>(), "after {before} lines");
        assert!(notes.len() > 2, "{notes:?}");
        for (n, page) in pages.iter().enumerate() {
            overlap_nothing(page, &format!("after {before} lines, page {n}"));
            // The rule is between the text and the footnote.
            let (note, text): (Vec<_>, Vec<_>) =
                page.shown.iter().filter(|s| s.y > 40.0).partition(|s| s.text.starts_with('n') || s.text == "1.");
            let Some(top) = note.iter().map(|s| s.y).reduce(f32::max) else { continue };
            let [rule] = &page.rules[..] else { panic!("{:?}", page.rules) };
            assert!(rule.y > top && text.iter().all(|s| s.y > rule.y), "after {before} lines, page {n}");
            // No line of it is alone.
            assert!(note.iter().any(|s| s.y < top - 5.0), "after {before} lines, page {n}");
        }
        // The text goes on under its last line's page, not on one of its own.
        let last = notes[notes.len() - 1];
        assert!(counts(&pages, "Text.")[last] > 0, "after {before} lines");
    }
}

/// Footnotes cited together follow one another over the pages they take.
#[test]
fn footnotes_follow_one_that_goes_on() {
    let (a, b) = (marked("a", 1500), marked("b", 200));
    let pages = export(&format!("One[^a] two[^b]\n\nNext.\n\n[^a]: {}\n\n[^b]: {}\n", a.join(" "), b.join(" ")));
    once_in_order(&pages, &[a, b].concat());
    assert_eq!(pages_with(&pages, "Next").len(), 1);
    pages.iter().for_each(|p| overlap_nothing(p, "two footnotes"));
}

/// Footnotes only other footnotes refer to are after the text, each once,
/// though one of them refers to another.
#[test]
fn footnotes_of_footnotes_are_there_once() {
    let pages = export("A[^a].\n\n[^a]: One[^b].\n\n[^b]: Two[^c].\n\n[^c]: Three[^b].\n");
    once_in_order(&pages, &["Two".into(), "One".into(), "Three".into()]);
}

/// A line of one is never broken, so one taller than a page is an error.
#[test]
fn a_line_of_a_footnote_taller_than_a_page_is_an_error_where_it_is_cited() {
    let tall = format!("$@mat({})$", (0..90).map(|i| i.to_string()).collect::<Vec<_>>().join("; "));
    for note in [tall.clone(), format!("{} {tall}", marked("n", 300).join(" "))] {
        let src = noted(&note, 3, 0);
        let errors = to_pdf(&rinc::analyze(src.as_str())).unwrap_err();
        let [d] = &errors[..] else { panic!("{errors:?}") };
        assert_eq!(
            (&src[d.span.clone()], d.message.as_str()),
            ("[^n]", "this line, or one of its footnote, is too tall for a page")
        );
    }
}

/// The first text starting with `t` on `page`.
fn at<'p>(page: &'p Page, t: &str) -> &'p read::Shown {
    page.shown.iter().find(|s| s.text.starts_with(t)).unwrap_or_else(|| panic!("no {t} in {page:?}"))
}

/// Which of `pages` show `t`.
fn pages_with(pages: &[Page], t: &str) -> Vec<usize> {
    (0..pages.len()).filter(|&p| pages[p].shown.iter().any(|s| s.text.starts_with(t))).collect()
}

#[test]
fn merged_cells_are_drawn_over_all_they_cover() {
    let wide = "merged over two columns and so on a single line of its own";
    let src = format!(
        "@table(align=[left, center, left])\n@header(a; b; c)\n@row({wide}; <; c1)\n@row(tall; b2; c2)\n@row(^; b3; c3)\n@end(table)"
    );
    let pages = export(&src);
    let page = &pages[0];
    // Wider than a third of the page, with the cell beside it.
    let y = at(page, "merged").y;
    assert!(page.shown.iter().filter(|s| s.text.len() > 1 && wide.contains(s.text.trim())).all(|s| s.y == y));
    assert_eq!(at(page, "c1").y, y);
    // At the top of its rows, which are as they were.
    assert_eq!(at(page, "tall").y, at(page, "b2").y);
    assert!(at(page, "b3").y < at(page, "b2").y - 10.0);
}

#[test]
fn rows_all_joined_are_still_a_line_high() {
    let pages = export("@table()\n@header(a; b)\n@row(x; y)\n@row(^; ^)\n@row(^; ^)\n@row(z; w)\n@end(table)");
    let gap = |a: &str, b: &str| at(&pages[0], a).y - at(&pages[0], b).y;
    assert!((gap("x", "z") - 3.0 * gap("a", "x")).abs() < 0.1, "{} {}", gap("x", "z"), gap("a", "x"));
}

#[test]
fn the_header_repeats_on_each_page_and_nothing_else_does() {
    let words = marked("w", 200);
    let pages = export(&table(2, &words));
    assert!(pages.len() > 2);
    once_in_order(&pages, &words);
    for page in &pages {
        assert!(at(page, "H0").y > at(page, "w").y);
        assert_eq!(page.shown.iter().filter(|s| s.text == "H1").count(), 1);
    }
}

/// The rows of a file go on over pages as a table's own do, its cells' text
/// as it is, line breaks and all.
#[test]
fn a_files_rows_go_on_under_its_header_with_nothing_lost() {
    let words = marked("w", 300);
    let rows: String = words.chunks(3).map(|r| format!("{},\"**{}**\n{}\"\n", r[0], r[1], r[2])).collect();
    let pages = export_with("@table(\"a.csv\", align=[left, right])", &format!("Key,Value\n{rows}"));
    assert!(pages.len() > 2, "{}", pages.len());
    once_in_order(&pages, &words);
    assert_eq!(pages_with(&pages, "Key"), (0..pages.len()).collect::<Vec<_>>());
    assert_eq!(text(&pages).matches("**").count(), 200);
    assert!(at(&pages[0], "w0002").y < at(&pages[0], "**w0001**").y, "on a line of its own");
}

/// Blank ones too, as the editor shows them.
#[test]
fn a_files_cell_keeps_each_of_its_line_breaks() {
    let pages = export_with("@table(\"a.csv\")", "K,V\none,\"a1\r\nb1\"\ntwo,\"a2\n\n\nb2\"\nthree,\"\nb3\"\n");
    let y = |t: &str| at(&pages[0], t).y;
    let line = y("a1") - y("b1");
    assert!(line > 0.0);
    assert!((y("a2") - y("b2") - 3.0 * line).abs() < 0.1, "two blank lines: {} of {line}", y("a2") - y("b2"));
    assert!((y("three") - y("b3") - line).abs() < 0.1, "a blank first line");
    // Those it ends with too: they are lines below its text.
    let pages = export_with("@table(\"a.csv\")", "K\none\n\"two\n\"\n\"three\r\n\r\n\"\nfour\n");
    let y = |t: &str| at(&pages[0], t).y;
    let row = y("one") - y("two");
    assert!((y("two") - y("three") - row - line).abs() < 0.1, "a blank last line");
    assert!((y("three") - y("four") - row - 2.0 * line).abs() < 0.1, "two");
}

#[test]
fn rows_tied_by_a_merged_cell_stay_on_one_page_if_they_can() {
    let rows = "@row(t1; u1)\n@row(^; u2)\n@row(^; u3)\n@row(^; u4)\n";
    let mut split = 0;
    for before in 0..40 {
        let table = format!("@table()\n@header(a; b)\n@row(first; x)\n{rows}@end(table)");
        let pages = export(&("Text.\n\n".repeat(before) + &table));
        let with: Vec<Vec<usize>> = ["t1", "u1", "u4"].iter().map(|t| pages_with(&pages, t)).collect();
        assert!(with[0] == with[1] && with[1] == with[2], "after {before}: {with:?}");
        split += usize::from(pages_with(&pages, "first") != with[0]);
    }
    assert!(split > 0, "none was at a page's end");
}

/// Rows a merged cell ties, too many for a page, go on between rows.
#[test]
fn rows_tied_over_pages_are_each_whole() {
    for (headers, before) in [(0, 0), (1, 0), (1, 7), (1, 20), (2, 27)] {
        let mut rows: Vec<Vec<Cell>> = (0..headers).map(|_| vec![cell("h", 1, 1, 1), cell("g", 1, 1, 1)]).collect();
        for r in 0..30 {
            let first = if r == 0 { cell("m", 1, 1, 30) } else { Cell::Joined };
            rows.push(vec![first, cell(&format!("r{r:02}l"), 4, 1, 1)]);
        }
        let pages = lay_out(headers, rows, before);
        for r in 0..30 {
            let on: Vec<usize> = (0..4).map(|i| pages_with(&pages, &format!("r{r:02}l{i:03}"))[0]).collect();
            assert!(on.iter().all(|p| *p == on[0]), "{headers} {before}: row {r} is on {on:?}");
        }
        let first = pages_with(&pages, "r00l000")[0];
        assert!(headers == 0 || pages_with(&pages, "h000")[0] == first, "{before}: its header is apart");
    }
}

/// Headings over a table are on the page it starts on.
#[test]
fn headings_stay_with_the_table_under_them() {
    let table = "@table(caption=\"Cap\")\n@header(Head)\n@row(First)\n@row(Second)\n@end(table)\n";
    for heading in ["# Title\n\n", "# Title\n\n## Under\n\n", "# Title[^n]\n\n[^n]: Noted.\n\n"] {
        let mut moved = 0;
        for before in 15..40 {
            let pages = export(&format!("{}{heading}{table}", "Text.\n\n".repeat(before)));
            let on = |t: &str| pages_with(&pages, t)[0];
            assert_eq!([on("Title"), on("Cap"), on("Head")], [on("First"); 3], "{heading:?} after {before}");
            moved += usize::from(pages.len() > 1 && !pages[1].shown.is_empty() && on("Title") == 1);
        }
        assert!(moved > 5, "{heading:?}: {moved}");
    }
    for before in 30..45 {
        let pages = export(&format!(
            "{}# Title\n\n## Under\n\n@table()\n@header(Head)\n@end(table)\n",
            "Text.\n\n".repeat(before)
        ));
        let on = |t: &str| pages_with(&pages, t)[0];
        assert_eq!([on("Title"), on("Under")], [on("Head"); 2], "a header alone, after {before}");
    }
    // One with a first row no page holds with it is over the row's start.
    let tall = lay_out_headed(vec![vec![cell("h", 1, 1, 1)], vec![cell("r", 43, 1, 1)]], 5);
    assert_eq!([pages_with(&tall, "Title")[0], pages_with(&tall, "h000")[0], pages_with(&tall, "r000")[0]], [0; 3]);
}

/// A heading over a table never takes its header from its first row, nor is
/// left behind when its footnote is the caption's too.
#[test]
fn a_heading_over_a_tall_start_gives_way() {
    for lines in 38..45 {
        let pages = lay_out_headed(vec![vec![cell("h", lines, 1, 1)], vec![cell("r", 1, 1, 1)]], 5);
        let [head, row] = [format!("h{:03}", lines - 1), "r000".into()].map(|t| pages_with(&pages, &t)[0]);
        assert_eq!(head, row, "a header of {lines} lines");
        assert_eq!(pages_with(&pages, "h000")[0], head, "a header of {lines} lines is whole");
    }
    let text = |t: &str| Inline::Text(t.into());
    // With a footnote of one line, and of over half a page.
    for (lines, note) in (30..46).map(|lines| (lines, 1)).chain((12..24).map(|lines| (lines, 25))) {
        let rows = vec![vec![cell("h", 1, 1, 1)], vec![cell("r", lines, 1, 1)]];
        let caption = vec![text("Cap"), Inline::Note(1)];
        let blocks = [
            vec![Block::Paragraph(vec![text("Text.")]); 5],
            vec![Block::Heading { level: 1, content: vec![text("Title"), Inline::Note(1)] }],
            vec![Block::Table(Table { id: 0, aligns: vec![Align::Left], headers: 1, rows, caption })],
        ]
        .concat();
        let noted = (0..note).flat_map(|_| [text("Noted."), Inline::Break]).collect();
        let notes = vec![vec![Block::Paragraph(noted)]];
        let pdf = rinpdf::pdf(&Document { blocks, notes, ..Document::default() }).unwrap();
        let pages = read::pages(&pdf.bytes);
        let on = ["Title", "Cap", "h000", "r000"].map(|t| pages_with(&pages, t)[0]);
        assert_eq!(on, [on[0]; 4], "a row of {lines} lines, a footnote of {note}");
    }
}

fn lay_out_headed(rows: Vec<Vec<Cell>>, before: usize) -> Vec<Page> {
    let mut blocks = vec![Block::Paragraph(vec![Inline::Text("Text.".into())]); before];
    blocks.push(Block::Heading { level: 1, content: vec![Inline::Text("Title".into())] });
    let aligns = vec![Align::Left; rows[0].len()];
    blocks.push(Block::Table(Table { id: 0, aligns, headers: 1, rows, caption: Vec::new() }));
    let pdf = rinpdf::pdf(&Document { blocks, ..Document::default() }).unwrap();
    read::pages(&pdf.bytes)
}

#[test]
fn a_merged_cell_taller_than_a_page_flows_on_beside_its_rows() {
    let long = marked("m", 700);
    let mut src = format!("@table()\n@header(a; b)\n@row({}; r00)\n", long.join(" "));
    (1..60).for_each(|i| src += &format!("@row(^; r{i:02})\n"));
    let pages = export(&(src + "@row(end; e)\n@end(table)"));
    once_in_order(&pages, &long);
    once_in_order(&pages, &(0..60).map(|i| format!("r{i:02}")).collect::<Vec<_>>());
    assert!(pages.len() >= 2 && at(&pages[1], "m").y == at(&pages[1], "r").y, "both go on from the top");
    assert!(pages.iter().all(|p| p.shown.iter().any(|s| s.text == "a")), "under the header");
}

/// `table` captioned with `text`, after `lines` of text.
fn captioned(lines: usize, text: &str, table: &str) -> String {
    "Text.\n\n".repeat(lines) + &table.replacen("@table()", &format!("@table(caption=@format({text}))"), 1)
}

#[test]
fn the_caption_is_above_the_header_with_its_note_and_the_first_row() {
    let table = table(1, &["first".into(), "second".into()]);
    let mut moved = 0;
    for lines in 15..34 {
        let pages = export(&(captioned(lines, "Cap[^n] of it", &table) + "\n[^n]: Noted.\n"));
        let [on] = pages_with(&pages, "Cap")[..] else { panic!("{pages:?}") };
        assert_eq!(pages_with(&pages, "H0")[0], on, "after {lines} lines");
        for t in ["first", "Noted"] {
            assert_eq!(pages_with(&pages, t), [on], "{t} after {lines} lines");
        }
        let y = |t: &str| at(&pages[on], t).y;
        assert!(y("Cap") > y("H0") && y("H0") > y("first") && y("first") > y("Noted"), "{lines}");
        moved += usize::from(on > 0 && lines < 30);
    }
    assert!(moved > 0, "none was at a page's end");
}

/// It moves with what must follow it, and with no more than fits a page.
#[test]
fn a_caption_stays_with_the_first_lines_of_a_row_no_page_holds() {
    let words = marked("w", 900);
    for lines in 0..36 {
        let pages = export(&captioned(lines, "Cap", &table(1, &[words.join(" ")])));
        once_in_order(&pages, &words);
        let on = pages_with(&pages, "Cap");
        assert_eq!((on.len(), on[0]), (1, pages_with(&pages, "w0000")[0]), "after {lines} lines");
        assert!(on[0] <= 1, "after {lines} lines");
    }
}

#[test]
fn a_caption_no_page_holds_is_set_as_text_is() {
    let caption = marked("c", 900);
    let pages = export(&captioned(3, &caption.join(" "), &table(1, &["first".into(), "second".into()])));
    once_in_order(&pages, &caption);
    let last = pages_with(&pages, "c0899");
    assert!(last[0] > 0 && pages_with(&pages, "c0000") == [0]);
    assert_eq!((pages_with(&pages, "H0"), pages_with(&pages, "first")), (last.clone(), last));
}

/// A callout's background is drawn as it grows, so before the text on it.
#[test]
fn a_callouts_background_is_under_a_merged_cells_text() {
    let long = marked("m", 90);
    let src = format!(
        "@callout(note)\n@table()\n@header(a; b)\n@row({}; x)\n@row(^; y)\n@row(^; z)\n@end(table)\n@end(callout)\n",
        long.join(" ")
    );
    let pages = export(&src);
    assert!(!pages[0].boxes.is_empty());
    for b in pages.iter().flat_map(|p| &p.boxes) {
        for s in &pages[0].shown[..b.after] {
            let over = s.x.0 < b.x.1 && s.x.1 > b.x.0 && s.y > b.y + 0.1 && s.y < b.y + b.height - 0.1;
            assert!(!over, "{s:?} is under {b:?}");
        }
    }
}

/// A cell over `columns` and `rows` of `lines`, each `name` and its number.
fn cell(name: &str, lines: usize, columns: usize, rows: usize) -> Cell {
    let mut content = Vec::new();
    for i in 0..lines {
        content.extend((i > 0).then_some(Inline::Break));
        content.push(Inline::Text(format!("{name}{i:03}")));
    }
    Cell::Own { content, columns, rows }
}

fn lay_out(headers: usize, rows: Vec<Vec<Cell>>, before: usize) -> Vec<Page> {
    lay_out_with(Vec::new(), Vec::new(), headers, rows, before)
}

fn lay_out_with(
    caption: Vec<Inline>,
    notes: Vec<Vec<Block>>,
    headers: usize,
    rows: Vec<Vec<Cell>>,
    before: usize,
) -> Vec<Page> {
    let aligns = vec![Align::Left; rows[0].len()];
    let table = Table { id: 0, aligns, headers, rows, caption };
    let mut blocks = vec![Block::Paragraph(vec![Inline::Text("Text.".into())]); before];
    blocks.push(Block::Table(table));
    let pdf = rinpdf::pdf(&Document { blocks, notes, ..Document::default() }).unwrap();
    assert!(pdf.problems.is_empty(), "{:?}", pdf.problems);
    let pages = read::pages(&pdf.bytes);
    pages.iter().enumerate().for_each(|(n, p)| inside(p, n + 1));
    pages
}

/// How many texts starting with `t` each page shows.
fn counts(pages: &[Page], t: &str) -> Vec<usize> {
    pages.iter().map(|p| p.shown.iter().filter(|s| s.text.starts_with(t)).count()).collect()
}

/// How high a line, a page and the space with a row are.
const LINE: f32 = 11.0 * 1.4;
const PAGE: f32 = LINES.1 - LINES.0;
const PAD: f32 = 4.0;

/// The specification's worked cases (`rinc/spec/tables.md`), a page being
/// 45 lines high.
#[test]
fn constraints_that_conflict_give_way_in_order() {
    let one = |name, lines| vec![cell(name, lines, 1, 1)];
    // A header under half a page, and a row that fits only without it: the
    // row starts where it is and goes on, under the header each time.
    let tall = lay_out(1, vec![one("h", 17), one("r", 36)], 0);
    assert_eq!((counts(&tall, "h"), counts(&tall, "r")), (vec![17, 17], vec![28, 8]));
    let later = lay_out(1, vec![one("h", 17), one("a", 1), one("r", 36)], 0);
    assert_eq!((counts(&later, "h"), counts(&later, "r")), (vec![17, 17], vec![26, 10]));
    // The same of rows tied by a merged cell.
    let mut rows = vec![vec![cell("h", 17, 1, 1), cell("g", 1, 1, 1)], vec![cell("m", 36, 1, 3), cell("a", 1, 1, 1)]];
    rows.extend(["b", "c"].map(|name| vec![Cell::Joined, cell(name, 1, 1, 1)]));
    let tied = lay_out(1, rows, 0);
    assert_eq!((counts(&tied, "h"), counts(&tied, "m")), (vec![17, 17], vec![28, 8]));
    assert_eq!(counts(&tied, "g"), [1, 1]);
    // A header over half a page is there once; the next row fits a page.
    let once = lay_out(1, vec![one("h", 30), one("r", 36)], 0);
    assert_eq!((counts(&once, "h"), counts(&once, "r")), (vec![30, 0], vec![15, 21]));
    // One with no room for a line under it is alone on its page.
    let alone = lay_out(1, vec![one("h", 45), one("r", 2)], 3);
    assert_eq!((counts(&alone, "h"), counts(&alone, "r")), (vec![0, 45, 0], vec![0, 0, 2]));
    // One taller than pages breaks as rows do, with rows or without.
    let long = lay_out(1, vec![one("h", 100), one("r", 1)], 0);
    assert_eq!((counts(&long, "h"), counts(&long, "r")), (vec![45, 45, 10], vec![0, 0, 1]));
    assert_eq!(counts(&lay_out(1, vec![one("h", 100)], 0), "h"), [45, 45, 10]);
    // A table of only a header stays whole if it can.
    assert_eq!(counts(&lay_out(2, vec![one("h", 10), one("i", 10)], 20), "h"), [0, 10]);
}

/// A line due that fits a page only without the header has one without;
/// the header is back on the next.
#[test]
fn a_repeated_header_is_left_out_only_for_a_line_that_wont_fit_under_it() {
    let number = |i: usize| Math::Atom { text: i.to_string(), class: Class::Ordinary, variant: Variant::Upright };
    let tall = Math::Table { rows: (0..30).map(|i| vec![number(i)]).collect(), align: Align::Left };
    let tall = Inline::Math(Formula::Set(tall));
    let formula = Cell::Own { content: vec![tall.clone()], columns: 1, rows: 1 };
    let one = |name, lines| vec![cell(name, lines, 1, 1)];
    let mut rows = vec![one("h", 20), one("a", 1), vec![formula], one("b", 20), one("c", 20)];
    let pages = lay_out(1, rows.clone(), 0);
    assert_eq!(counts(&pages, "h"), [20, 0, 20, 20], "{:?}", counts(&pages, "b"));
    rows.remove(2);
    assert_eq!(counts(&lay_out(1, rows, 0), "h"), [20, 20]);
    // The line may be a merged cell's, due beside a row begun before.
    let merged = Cell::Own { content: vec![Inline::Text("m".into()), Inline::Break, tall], columns: 1, rows: 2 };
    let two = |a, b| vec![a, cell(b, 1, 1, 1)];
    let rows =
        vec![two(cell("h", 20, 1, 1), "g"), two(merged, "a"), two(Cell::Joined, "b"), two(cell("c", 24, 1, 1), "d")];
    assert_eq!(counts(&lay_out(1, rows, 0), "h"), [20, 0, 20]);
}

#[test]
fn headings_over_several_columns_have_a_thin_rule_and_the_header_one() {
    let row = |cells: [(&str, usize); 4]| {
        cells.map(|(name, across)| if across == 0 { Cell::Joined } else { cell(name, 1, across, 1) }).to_vec()
    };
    let rows = vec![
        row([("a", 2), ("", 0), ("b", 2), ("", 0)]),
        row([("c", 1), ("d", 1), ("e", 1), ("f", 1)]),
        row([("x", 2), ("", 0), ("y", 1), ("z", 1)]),
    ];
    let pages = lay_out(2, rows, 0);
    let rules: Vec<(f32, bool)> = pages[0].rules.iter().map(|r| (r.height, r.x.1 - r.x.0 < 300.0)).collect();
    assert_eq!(rules, [(0.8, false), (0.3, true), (0.3, true), (0.5, false), (0.8, false)]);
    let y = |t: &str| at(&pages[0], t).y;
    let (thin, under) = (&pages[0].rules[1], &pages[0].rules[3]);
    assert!(thin.y < y("a") && thin.y > y("c") + 6.0 && under.y < y("c") && under.y > y("x") + 6.0);
    assert!(thin.x.0 <= at(&pages[0], "c").x.0 && thin.x.1 >= at(&pages[0], "d").x.1);
}

/// A number under `n`, another each time.
fn random(seed: &mut u64, n: usize) -> usize {
    *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
    ((*seed >> 33) % n as u64) as usize
}

/// A cell drawn: its name, its lines, and its first row and how many.
type Drawn = (String, usize, usize, usize);

/// A table of random rows and merged cells, how many rows are its header,
/// and its cells, whose names start with `h` in the header and `r` below.
fn random_table(seed: &mut u64) -> (usize, Vec<Vec<Cell>>, Vec<Drawn>) {
    let (columns, headers, body) = (1 + random(seed, 4), random(seed, 3), 1 + random(seed, 12));
    let mut taken = vec![vec![false; columns]; headers + body];
    let (mut rows, mut cells) = (Vec::new(), Vec::new());
    for r in 0..headers + body {
        let mut row = Vec::new();
        for c in 0..columns {
            if taken[r][c] {
                row.push(Cell::Joined);
                continue;
            }
            let end = if r < headers { headers } else { headers + body };
            let free = (c..columns).take_while(|&c| !taken[r][c]).count();
            let (across, down) = match random(seed, 4) {
                0 => (1 + random(seed, free), 1 + random(seed, (end - r).min(4))),
                _ => (1, 1),
            };
            taken[r..r + down].iter_mut().for_each(|row| row[c..c + across].fill(true));
            let lines = match random(seed, 12) {
                0 => 20 + random(seed, 90),
                1..4 => 2 + random(seed, 12),
                _ => 1,
            };
            let name = format!("{}{r:02}c{c}l", if r < headers { 'h' } else { 'r' });
            row.push(cell(&name, lines, across, down));
            cells.push((name, lines, r, down));
        }
        rows.push(row);
    }
    (headers, rows, cells)
}

/// Checks that no two texts of `page` are drawn over each other.
fn overlap_nothing(page: &Page, at: &str) {
    for (i, a) in page.shown.iter().enumerate() {
        for b in &page.shown[i + 1..] {
            // A mark is raised, and touches the text before it.
            let mark = [a, b].iter().any(|s| s.text.trim().chars().all(|c| c.is_ascii_digit()));
            let lines = if mark { 0.7 } else { 0.8 };
            let over = a.x.0 + 0.1 < b.x.1 && b.x.0 + 0.1 < a.x.1 && (a.y - b.y).abs() < lines * LINE;
            assert!(!over, "{at}: {a:?} and {b:?}");
        }
    }
}

/// How many of the `body` rows, after the header's, are on several pages,
/// `page` giving that of a line of a cell, by the cells they alone have; no
/// header's is merged with another row's. Each must fit neither under the
/// header nor, being the first, with it.
fn rows_split(body: std::ops::Range<usize>, cells: &[Drawn], page: &dyn Fn(&str, usize) -> usize) -> usize {
    let height = |r: usize| {
        let own = cells.iter().filter(|c| c.2 == r && c.3 == 1);
        own.map(|c| c.1).max().map_or(LINE, |lines| lines as f32 * LINE) + PAD
    };
    let head = PAD + (0..body.start).map(height).sum::<f32>();
    let repeats = body.start > 0 && head <= PAGE / 2.0;
    let first = body.start;
    let split = body.filter(|r| {
        let own = cells.iter().filter(|c| c.2 == *r && c.3 == 1);
        own.flat_map(|c| (0..c.1).map(|i| page(&c.0, i))).collect::<HashSet<_>>().len() > 1
    });
    split
        .inspect(|&r| {
            let taken = if repeats || r == first { head } else { 0.0 };
            assert!(height(r) + taken > PAGE - 0.1, "row {r} is split");
        })
        .count()
}

/// Every page rule of the specification that can be read off a page, on
/// random tables.
#[test]
fn random_tables_lose_repeat_and_overlap_nothing() {
    let mut seed = 11;
    let (mut repeated, mut split) = (0, 0);
    for round in 0..300 {
        let (headers, rows, cells) = random_table(&mut seed);
        let count = rows.len();
        let pages = lay_out(headers, rows, random(&mut seed, 40));
        // Where each text is: its page, how far down, and its edges.
        let mut found: HashMap<&str, Vec<(usize, f32)>> = HashMap::new();
        for (n, page) in pages.iter().enumerate() {
            for s in &page.shown {
                found.entry(s.text.as_str()).or_default().push((n, -s.y));
            }
            overlap_nothing(page, &format!("{round}, page {n}"));
        }
        let places =
            |name: &str, line: usize| found.get(format!("{name}{line:03}").as_str()).cloned().unwrap_or_default();
        let mut starts = vec![(0, f32::MIN); count];
        for (name, lines, row, _) in &cells {
            let first: Vec<_> = (0..*lines).map(|i| places(name, i)[0]).collect();
            assert!(first.windows(2).all(|w| w[0] < w[1]), "{round}: {name} is out of order");
            // Cells starting in one row start side by side.
            let start = &mut starts[*row];
            assert!(start.1 == f32::MIN || *start == first[0], "{round}: {name} starts beside its row");
            *start = first[0];
            for i in 0..*lines {
                let again = places(name, i);
                if name.starts_with('r') {
                    assert_eq!(again.len(), 1, "{round}: {name}{i:03}");
                } else {
                    // The header is on a page whole, or not at all.
                    assert_eq!(again.len(), places("h00c0l", 0).len(), "{round}: {name}{i:03}");
                    repeated += again.len() - 1;
                }
            }
        }
        let known: Vec<_> = starts.iter().filter(|s| s.1 > f32::MIN).collect();
        assert!(known.windows(2).all(|w| w[0] < w[1]), "{round}: rows are out of order");
        if cells.iter().all(|c| c.3 == 1 || c.2 >= headers) {
            split += rows_split(headers..count, &cells, &|name, line| places(name, line)[0].0);
        }
    }
    assert!(repeated > 100 && split > 10, "{repeated} {split}");
}

/// A row that fits a page, but not with the caption over it and its
/// footnotes, starts under the caption where it is, and goes on.
#[test]
fn a_row_too_tall_only_with_its_caption_is_broken_under_it() {
    let caption = |lines| match cell("cap", lines, 1, 1) {
        Cell::Own { content, .. } => content,
        Cell::Joined => unreachable!(),
    };
    let table = |row| vec![vec![cell("h", 1, 1, 1)], vec![cell("r", row, 1, 1)]];
    let pages = lay_out_with(caption(10), Vec::new(), 1, table(38), 0);
    assert_eq!((counts(&pages, "cap"), counts(&pages, "h")), (vec![10, 0], vec![1, 1]));
    assert!(counts(&pages, "r")[0] > 30);
    // Fifteen lines of a footnote, of smaller text, and the space above it.
    let mut noted = caption(1);
    noted.push(Inline::Note(1));
    let Cell::Own { content: note, .. } = cell("n", 15, 1, 1) else { unreachable!() };
    let pages = lay_out_with(noted, vec![vec![Block::Paragraph(note)]], 1, table(30), 5);
    assert_eq!((counts(&pages, "cap"), counts(&pages, "n")), (vec![1, 0], vec![15, 0]));
}

/// Captions of a few lines or many, with a footnote or none, above random
/// tables: each is there once, with the first line of its table under it if
/// a page can hold them.
#[test]
fn random_captions_stay_with_their_tables() {
    let mut seed = 5;
    let (mut together, mut apart) = (0, 0);
    for round in 0..200 {
        let (headers, rows, cells) = random_table(&mut seed);
        let lines = 1 + if random(&mut seed, 4) == 0 { random(&mut seed, 100) } else { random(&mut seed, 5) };
        let Cell::Own { content: mut caption, .. } = cell("cap", lines, 1, 1) else { unreachable!() };
        let noted = random(&mut seed, 2) == 0;
        let notes = if noted {
            caption.push(Inline::Note(1));
            vec![vec![Block::Paragraph(vec![Inline::Text("noted".into())])]]
        } else {
            Vec::new()
        };
        let pages = lay_out_with(caption, notes, headers, rows, random(&mut seed, 40));
        let on: Vec<usize> = (0..lines).map(|i| pages_with(&pages, &format!("cap{i:03}"))).map(|p| p[0]).collect();
        assert!(on.is_sorted(), "{round}");
        assert_eq!(counts(&pages, "cap").iter().sum::<usize>(), lines, "{round}: each line is there once");
        assert_eq!(counts(&pages, "noted").iter().sum::<usize>(), usize::from(noted), "{round}");
        // What a page holds of it: the header, whole, and a line of a row.
        let end = on[lines - 1];
        let first = |of: &str| cells.iter().find(|c| c.0.starts_with(of)).map(|c| pages_with(&pages, &c.0)[0]);
        let head: usize = (0..headers).map(|r| cells.iter().filter(|c| c.2 == r).map(|c| c.1).max().unwrap_or(1)).sum();
        let lowest = (lines + head + 1) as f32 * LINE + 60.0 + PAD * headers as f32;
        if cells.iter().all(|c| c.3 == 1) && lowest <= PAGE {
            together += 1;
            assert_eq!((on[0], first("r")), (end, Some(end)), "{round}: a caption is apart");
            assert!(headers == 0 || first("h") == Some(end), "{round}: a header is apart");
        } else if first("r") != Some(end) {
            apart += 1;
        }
    }
    assert!(together > 40 && apart > 10, "{together} {apart}");
}

/// The footnotes of a table's cells are each once, at the foot of the page
/// of the line referring to them, though the rows take several pages.
#[test]
fn a_cells_footnote_is_at_the_foot_of_its_page() {
    let cells: Vec<String> =
        (0..120).map(|i| if i % 3 == 0 { format!("c{i:03}[^{i}]") } else { format!("c{i:03}") }).collect();
    let notes: String = (0..120).step_by(3).map(|i| format!("[^{i}]: note{i:03}\n\n")).collect();
    let pages = export(&format!("{}\n{notes}{}", table(2, &cells), "Text.\n\n".repeat(50)));
    assert!(pages_with(&pages, "c").len() > 1 && pages.len() > 2);
    for i in (0..120).step_by(3) {
        let on = pages_with(&pages, &format!("c{i:03}"));
        assert_eq!(pages_with(&pages, &format!("note{i:03}")), on, "{i}");
        let y = |t: String| at(&pages[on[0]], &t).y;
        assert!(y(format!("note{i:03}")) < y(format!("c{i:03}")), "{i}");
    }
    pages.iter().for_each(|p| overlap_nothing(p, "a table"));
}

/// Those of a row that goes on are on the page of their own line.
#[test]
fn a_row_over_pages_has_its_footnotes_where_their_lines_are() {
    let words = marked("w", 900);
    let noted: Vec<String> =
        words.iter().enumerate().map(|(i, w)| if i % 50 == 0 { format!("{w}[^{i}]") } else { w.clone() }).collect();
    let notes: String = (0..900).step_by(50).map(|i| format!("\n[^{i}]: note{i:03}\n")).collect();
    let pages = export(&(table(1, &[noted.join(" ")]) + &notes));
    assert!(pages.len() > 1);
    for i in (0..900).step_by(50) {
        assert_eq!(pages_with(&pages, &format!("note{i:03}")), pages_with(&pages, &words[i]), "{i}");
    }
    pages.iter().for_each(|p| overlap_nothing(p, "a row"));
}

/// A header repeated shows its mark again, and not the footnote.
#[test]
fn a_repeated_header_doesnt_repeat_its_footnotes() {
    let rows: String = (0..100).map(|i| format!("@row(r{i:03})\n")).collect();
    let pages = export(&format!("@table()\n@header(Head[^h])\n{rows}@end(table)\n\n[^h]: Noted.\n"));
    assert!(pages.len() > 2);
    assert_eq!(pages_with(&pages, "Head").len(), pages.len());
    assert_eq!(pages_with(&pages, "Noted"), [0]);
}

/// One too long for a page starts on that of its row, and the rows go on
/// after it.
#[test]
fn a_cells_footnote_taller_than_a_page_goes_on() {
    let words = marked("n", 1500);
    for before in [0, 20, 38, 39, 40, 41, 42] {
        let table = table(2, &["a".into(), "b[^n]".into(), "c".into(), "d".into()]);
        let src = format!("{}{table}\n[^n]: {}\n", "Text.\n\n".repeat(before), words.join(" "));
        let pages = export(&src);
        once_in_order(&pages, &words);
        let on = pages_with(&pages, "H0")[0];
        assert_eq!((pages_with(&pages, "b"), pages_with(&pages, "n")[0]), (vec![on], on), "after {before} lines");
        pages.iter().for_each(|p| overlap_nothing(p, "a long footnote"));
    }
}

/// A footnote of `lines`.
fn note(name: &str, lines: usize) -> Vec<Block> {
    let Cell::Own { content, .. } = cell(name, lines, 1, 1) else { unreachable!() };
    vec![Block::Paragraph(content)]
}

/// A cell of `lines`, the first referring to footnote `n`.
fn noting(name: &str, lines: usize, n: usize) -> Cell {
    let Cell::Own { mut content, .. } = cell(name, lines, 1, 1) else { unreachable!() };
    content.insert(1, Inline::Note(n));
    Cell::Own { content, columns: 1, rows: 1 }
}

/// Of two footnotes no page holds together, the first is on one page: that
/// of their line, or of the row their cells start.
#[test]
fn the_first_of_two_footnotes_is_whole() {
    for before in 0..40 {
        let notes = || vec![note("a", 30), note("b", 30)];
        let cited = vec![Inline::Text("Cited".into()), Inline::Note(1), Inline::Note(2)];
        let mut blocks = vec![Block::Paragraph(vec![Inline::Text("Text.".into())]); before];
        blocks.push(Block::Paragraph(cited));
        let pdf = rinpdf::pdf(&Document { blocks, notes: notes(), ..Document::default() }).unwrap();
        let line = read::pages(&pdf.bytes);
        let row = vec![noting("Cited", 1, 1), noting("d", 1, 2)];
        let row = lay_out_with(Vec::new(), notes(), 1, vec![vec![cell("h", 1, 1, 1), cell("h", 1, 1, 1)], row], before);
        for pages in [line, row] {
            let on = pages_with(&pages, "Cited");
            assert_eq!((pages_with(&pages, "a"), pages_with(&pages, "b")[0]), (on.clone(), on[0]), "after {before}");
        }
    }
}

/// The contents give a heading the page it is on, though its footnote sent it
/// there.
#[test]
fn the_contents_know_where_a_heading_with_a_footnote_is() {
    for (lines, before) in [2, 120].into_iter().flat_map(|lines| (0..45).map(move |before| (lines, before))) {
        let mut blocks = vec![Block::Paragraph(vec![Inline::Text("Text.".into())]); before];
        blocks.push(Block::Heading { level: 1, content: vec![Inline::Text("Top".into()), Inline::Note(1)] });
        blocks.push(Block::Paragraph(vec![Inline::Text("End".into())]));
        let (toc, notes) = (Some("Contents".into()), vec![note("a", lines)]);
        let pdf = rinpdf::pdf(&Document { toc, blocks, notes, ..Document::default() }).unwrap();
        let pages = read::pages(&pdf.bytes);
        let entry = at(&pages[0], "Top");
        let number = pages[0].shown.iter().filter(|s| s.y == entry.y).max_by(|a, b| a.x.0.total_cmp(&b.x.0)).unwrap();
        let on = pages_with(&pages, "Top")[1];
        assert_eq!(number.text, (on + 1).to_string(), "{lines} after {before}");
    }
}

/// The first is as whole as it would be alone, over a paragraph's other lines
/// or under a heading.
#[test]
fn a_second_footnote_doesnt_break_the_first() {
    let cited = || vec![Inline::Text("Cited".into()), Inline::Note(1), Inline::Note(2)];
    let Cell::Own { mut content, .. } = cell("r", 3, 1, 1) else { unreachable!() };
    content.splice(1..1, [Inline::Note(1), Inline::Note(2)]);
    let heading = vec![
        Block::Heading { level: 1, content: cited() },
        Block::Paragraph(vec![Inline::Text("r000".into())]),
        Block::Paragraph(vec![Inline::Text("End".into())]),
    ];
    for (lines, blocks) in [(53, vec![Block::Paragraph(content)]), (52, heading)] {
        let notes = vec![note("a", lines), note("b", 30)];
        let pdf = rinpdf::pdf(&Document { blocks, notes, ..Document::default() }).unwrap();
        let pages = read::pages(&pdf.bytes);
        assert_eq!(pages_with(&pages, "a"), [0], "{lines} lines");
    }
}

/// A section after one with a long footnote has its own on its page, whatever
/// is between the two.
#[test]
fn a_footnote_held_by_a_heading_doesnt_hold_up_the_next() {
    let heading =
        |name: &str, n| Block::Heading { level: 1, content: vec![Inline::Text(name.into()), Inline::Note(n)] };
    let rows = ["h", "r"].map(|name| vec![cell(name, 1, 1, 1)]).to_vec();
    let table = Block::Table(Table { id: 0, aligns: vec![Align::Left], headers: 1, rows, caption: Vec::new() });
    for under in [table, Block::Code("r000\n".into()), Block::Quote(vec![Block::Code("r000\n".into())])] {
        let blocks =
            vec![heading("Top", 1), under, heading("Next", 2), Block::Paragraph(vec![Inline::Text("End".into())])];
        let notes = vec![note("a", 120), note("b", 1)];
        let pdf = rinpdf::pdf(&Document { blocks, notes, ..Document::default() }).unwrap();
        let pages = read::pages(&pdf.bytes);
        assert_eq!([pages_with(&pages, "Top")[0], pages_with(&pages, "r")[0], pages_with(&pages, "a")[0]], [0; 3]);
        assert_eq!(pages_with(&pages, "Next"), pages_with(&pages, "b"));
    }
}

/// A header's footnote leaves room for the first row, and the start of its.
#[test]
fn a_header_with_a_footnote_isnt_alone() {
    for before in 0..40 {
        let rows = vec![vec![noting("h", 1, 1)], vec![noting("r", 1, 2)], vec![cell("s", 1, 1, 1)]];
        let pages = lay_out_with(Vec::new(), vec![note("a", 20), note("b", 40)], 1, rows, before);
        let on = pages_with(&pages, "h")[0];
        assert_eq!((pages_with(&pages, "r"), pages_with(&pages, "a")), (vec![on], vec![on]), "after {before} lines");
        assert_eq!(pages_with(&pages, "b")[0], on, "after {before} lines");
    }
}

/// So does one too long for the page: it starts under the two, and rows tied
/// by a merged cell are still together.
#[test]
fn a_header_with_a_long_footnote_isnt_alone() {
    for (lines, before) in (48..96).flat_map(|lines| [(lines, 0), (lines, 10)]) {
        let rows = vec![vec![noting("h", 1, 1)], vec![cell("r", 1, 1, 1)], vec![cell("s", 1, 1, 1)]];
        let pages = lay_out_with(Vec::new(), vec![note("a", lines)], 1, rows, before);
        let on = pages_with(&pages, "h")[0];
        assert_eq!((pages_with(&pages, "r"), pages_with(&pages, "a")[0]), (vec![on], on), "{lines} after {before}");
        // The second row of a header is under the first.
        let rows = vec![vec![cell("g", 1, 1, 1)], vec![noting("h", 1, 1)], vec![cell("r", 1, 1, 1)]];
        let pages = lay_out_with(Vec::new(), vec![note("a", lines)], 2, rows, before);
        let on = pages_with(&pages, "g")[0];
        assert_eq!([pages_with(&pages, "h")[0], pages_with(&pages, "r")[0]], [on; 2], "{lines} after {before}");
        if lines < 52 {
            // It is whole under the header and the first row's first line.
            continue;
        }
        let mut rows = vec![vec![noting("h", 1, 1), cell("h", 1, 1, 1)], vec![cell("m", 27, 1, 3), cell("r", 9, 1, 1)]];
        rows.extend(vec![vec![Cell::Joined, cell("r", 9, 1, 1)]; 2]);
        let pages = lay_out_with(Vec::new(), vec![note("a", lines)], 1, rows, before);
        assert_eq!((pages_with(&pages, "m").len(), pages_with(&pages, "r").len()), (1, 1), "{lines} after {before}");
    }
}

/// Nor is a heading, over text or a table, or a caption; nor a paragraph's
/// first line.
#[test]
fn what_is_over_a_long_footnote_isnt_alone() {
    let text = |t: &str| vec![Inline::Text(t.into())];
    let cited = |t: &str| vec![Inline::Text(t.into()), Inline::Note(1)];
    let heading = |content| Block::Heading { level: 1, content };
    let table = |caption| {
        let rows = ["h", "r", "s"].map(|name| vec![cell(name, 1, 1, 1)]).to_vec();
        Block::Table(Table { id: 0, aligns: vec![Align::Left], headers: 1, rows, caption })
    };
    let Cell::Own { mut content, .. } = cell("r", 7, 1, 1) else { unreachable!() };
    content.insert(1, Inline::Note(1));
    let cases = [
        vec![heading(cited("Top")), Block::Paragraph(text("r000"))],
        vec![heading(cited("Top")), table(Vec::new())],
        vec![heading(cited("Top")), table(text("Caption"))],
        vec![table(cited("Top"))],
        vec![Block::Callout {
            heading: cited("Top"),
            blocks: vec![Block::Paragraph(text("r000"))],
            bar: [0; 3],
            background: Some([240; 3]),
        }],
        vec![Block::Definitions(vec![(cited("Top"), vec![vec![Block::Paragraph(text("r000"))]])])],
        vec![Block::Paragraph(content)],
    ];
    for (lines, before) in (53..58).chain([120]).flat_map(|lines| (0..40).step_by(3).map(move |before| (lines, before)))
    {
        // A page can hold one of 53 lines with a line of text, but not a heading.
        for (n, case) in cases.iter().enumerate().filter(|(n, _)| lines > 53 || *n < 3) {
            let mut blocks = vec![Block::Paragraph(text("Text.")); before];
            blocks.extend(case.iter().cloned());
            let pdf = rinpdf::pdf(&Document { blocks, notes: vec![note("a", lines)], ..Document::default() }).unwrap();
            assert!(pdf.problems.is_empty(), "{:?}", pdf.problems);
            let pages = read::pages(&pdf.bytes);
            pages.iter().enumerate().for_each(|(n, p)| inside(p, n + 1));
            let at = format!("case {n}, {lines} after {before}");
            let (top, under) = if n == 6 { ("r000", "r001") } else { ("Top", "r000") };
            let on = pages_with(&pages, top)[0];
            assert_eq!((pages_with(&pages, under)[0], pages_with(&pages, "a")[0]), (on, on), "{at}");
        }
    }
}

/// Nor is a heading over another, or a figure: what is under it goes to the
/// next page only if it has no room over the start of the footnote.
#[test]
fn a_heading_over_a_long_footnote_has_what_fits_under_it() {
    let heading = |level, content| Block::Heading { level, content };
    let text = |t: &str| vec![Inline::Text(t.into())];
    let code = |lines: usize| Block::Code((0..lines).map(|i| format!("r{i:03}\n")).collect());
    for under in [vec![heading(2, text("Sub")), Block::Paragraph(text("r000"))], vec![code(1)], vec![code(40)]] {
        let mut blocks = vec![heading(1, vec![Inline::Text("Top".into()), Inline::Note(1)])];
        blocks.extend(under);
        let pdf = rinpdf::pdf(&Document { blocks, notes: vec![note("a", 120)], ..Document::default() }).unwrap();
        let pages = read::pages(&pdf.bytes);
        assert_eq!([pages_with(&pages, "Top")[0], pages_with(&pages, "a")[0]], [0; 2]);
        assert_eq!(pages_with(&pages, "r"), [0]);
    }
}

/// A row that no page holds with its footnote, or rows tied by a merged cell,
/// are on the page where it starts, if one holds them with that.
#[test]
fn a_row_with_a_long_footnote_is_whole() {
    for (lines, count) in
        [40, 44, 48, 52, 60, 120].into_iter().flat_map(|lines| (0..45).step_by(3).map(move |count| (lines, count)))
    {
        let long = |name: &str, count: usize, rows: usize| {
            let Cell::Own { mut content, .. } = cell(name, count, 1, rows) else { unreachable!() };
            content.insert(1, Inline::Note(1));
            Cell::Own { content, columns: 1, rows }
        };
        let start = || {
            let mut rows = vec![vec![cell("h", 1, 1, 1), cell("h", 1, 1, 1)]];
            rows.extend((0..count).map(|_| vec![cell("s", 1, 1, 1), cell("s", 1, 1, 1)]));
            rows
        };
        let mut rows = start();
        rows.push(vec![long("r", 12, 1), cell("r", 1, 1, 1)]);
        let mut tied = start();
        tied.push(vec![long("r", 1, 12), cell("r", 1, 1, 1)]);
        tied.extend((0..11).map(|_| vec![Cell::Joined, cell("r", 1, 1, 1)]));
        for rows in [rows, tied] {
            let pages = lay_out_with(Vec::new(), vec![note("a", lines)], 1, rows, 0);
            let on = pages_with(&pages, "r");
            assert_eq!((on.len(), pages_with(&pages, "a")[0]), (1, on[0]), "{lines} under {count}");
        }
    }
}

/// But a caption's footnote isn't broken for that, nor the table moved.
#[test]
fn a_captions_footnote_is_whole_over_a_tall_row() {
    // Too tall for a page with all of these.
    for count in 40..48 {
        let caption = vec![Inline::Text("Cited".into()), Inline::Note(1)];
        let rows = vec![vec![cell("h", 1, 1, 1)], vec![cell("r", count, 1, 1)]];
        let pages = lay_out_with(caption, vec![note("a", 3)], 1, rows, 10);
        assert_eq!((pages_with(&pages, "Cited"), pages_with(&pages, "a")), (vec![0], vec![0]), "{count} lines");
    }
}

/// A line no page holds with a footnote is no error if one before it refers
/// to that too, nor are two lines of a footnote no page holds together.
#[test]
fn tall_lines_that_fit_apart_are_no_error() {
    let tall = |rows: usize| format!("$@mat({})$", vec!["1"; rows].join("; "));
    let words = marked("w", 18).join(" ");
    let again =
        format!("@table()\n@header(h)\n@row(a[^n])\n@row({}[^n])\n@end(table)\n\n[^n]: {}\n", tall(30), tall(30));
    let caption = again.replace("@table()", "@table(caption=@format(Cap[^n]))").replace("a[^n]", "a");
    let heading = format!("# Title[^n]\n\n{}", again.replace("a[^n]", "a"));
    let close = format!("{}\n[^n]: {} {words} {}\n", table(1, &["a[^n]".into()]), tall(38), tall(38));
    // The line set first has it, in whichever cell that is.
    let low = format!("{} {}[^n]", marked("v", 200).join(" "), tall(30));
    let low = format!("{}\n[^n]: {}\n", table(2, &[low, "b[^n]".into()]), tall(30));
    let beside = |cells: &[String]| format!("{}\n[^n]: {}\n", table(cells.len(), cells), tall(30));
    let level = beside(&[format!("{}[^n]", tall(30)), "b[^n]".into()]);
    let under = beside(&[format!("{}[^n]", tall(30)), format!("{}[^n]", marked("v", 200).join(" "))]);
    // One held since a heading that isn't right over the table.
    let held = format!("# Title[^n]\n\n@code()\na\n@end(code)\n\n{}", table(1, &[format!("{}[^n]", tall(40))]));
    let held = format!("{held}\n[^n]: {} {} {}\n", tall(34), marked("v", 36).join(" "), tall(34));
    for src in [again, caption, heading, close, low, level, under, held] {
        assert!(export(&src).len() > 1, "{src}");
    }
}

/// On a page with the rest of a footnote, a header is only over rows that
/// have room there, and rows tied by a merged cell stay together.
#[test]
fn rows_past_a_footnote_that_goes_on_are_whole() {
    for (lines, count) in (55..110).flat_map(|lines| [(lines, 10), (lines, 20), (lines, 30)]) {
        let start = || vec![vec![cell("h", 1, 1, 1), cell("h", 1, 1, 1)], vec![noting("n", 1, 1), cell("n", 1, 1, 1)]];
        let mut rows = start();
        rows.push(vec![cell("r", count, 1, 1), cell("r", 1, 1, 1)]);
        let pages = lay_out_with(Vec::new(), vec![note("a", lines)], 1, rows, 0);
        assert_eq!(pages_with(&pages, "r").len(), 1, "a row of {count}, a footnote of {lines}");
        assert_eq!(pages_with(&pages, "h"), [0, pages_with(&pages, "r")[0]], "{count}, {lines}");
        let mut rows = start();
        rows.push(vec![cell("m", 1, 1, 3), cell("r", count / 3, 1, 1)]);
        rows.extend(vec![vec![Cell::Joined, cell("r", count / 3, 1, 1)]; 2]);
        let pages = lay_out_with(Vec::new(), vec![note("a", lines)], 1, rows, 0);
        assert_eq!(pages_with(&pages, "r").len(), 1, "tied rows of {count}, a footnote of {lines}");
        assert_eq!(pages_with(&pages, "h"), [0, pages_with(&pages, "r")[0]], "tied, {count}, {lines}");
    }
}

/// Rows on a page with the rest of a caption's footnote are whole if they can
/// be, tied ones together, and a header is only over some.
#[test]
fn rows_past_a_captions_long_footnote_are_whole() {
    for (lines, count) in (55..110).flat_map(|lines| [(lines, 9), (lines, 15), (lines, 21)]) {
        let cited = || vec![Inline::Text("Cited".into()), Inline::Note(1)];
        let header = || vec![cell("h", 1, 1, 1), cell("h", 1, 1, 1)];
        let (mut rows, mut tied) = (vec![header()], vec![header()]);
        for name in ["r", "s", "t", "u"] {
            rows.push(vec![cell(name, count, 1, 1), cell(name, 1, 1, 1)]);
            tied.push(vec![cell("m", 1, 1, 3), cell(name, count / 3, 1, 1)]);
            tied.extend(vec![vec![Cell::Joined, cell(name, count / 3, 1, 1)]; 2]);
        }
        for (kind, rows) in [("rows", rows), ("tied rows", tied)] {
            let pages = lay_out_with(cited(), vec![note("a", lines)], 1, rows, 0);
            let at = format!("{kind} of {count}, a footnote of {lines}");
            let on: Vec<_> = ["r", "s", "t", "u"].iter().flat_map(|name| pages_with(&pages, name)).collect();
            assert_eq!(on.len(), 4, "{at}: {on:?}");
            assert!(pages_with(&pages, "h").iter().all(|page| on.contains(page)), "{at}: a header is alone");
        }
    }
}

/// The lines referring to a footnote, and how many it has.
type Noted = (Vec<String>, usize);

/// Adds footnotes of up to `most` lines to some of the lines of `rows`:
/// their text, and where they are.
fn with_notes(seed: &mut u64, rows: &mut [Vec<Cell>], most: usize) -> (Vec<Vec<Block>>, Vec<Noted>) {
    let (mut notes, mut lines) = (Vec::new(), Vec::<Noted>::new());
    for cell in rows.iter_mut().flatten() {
        let Cell::Own { content, .. } = cell else { continue };
        let mut noted = Vec::new();
        for inline in content.drain(..) {
            let line = if let Inline::Text(t) = &inline { Some(t.clone()) } else { None };
            noted.push(inline);
            let Some(line) = line.filter(|_| random(seed, 8) == 0) else { continue };
            if !lines.is_empty() && random(seed, 6) == 0 {
                // One referred to before.
                let n = random(seed, lines.len());
                lines[n].0.push(line);
                noted.push(Inline::Note(n + 1));
                continue;
            }
            let count = 1 + if random(seed, 3) == 0 { random(seed, most) } else { 0 };
            let Cell::Own { content: text, .. } = self::cell(&format!("n{:02}l", lines.len()), count, 1, 1) else {
                unreachable!()
            };
            notes.push(vec![Block::Paragraph(text)]);
            lines.push((vec![line], count));
            noted.push(Inline::Note(lines.len()));
        }
        *content = noted;
    }
    (notes, lines)
}

/// Footnotes in random tables, short ones and ones of more than a page.
#[test]
fn random_cells_keep_their_footnotes() {
    let mut seed = 3;
    let (mut noted, mut long, mut apart) = (0, 0, 0);
    for round in 0..300 {
        let (headers, mut rows, cells) = random_table(&mut seed);
        let most = if round % 3 == 0 { 120 } else { 4 };
        let (notes, lines) = with_notes(&mut seed, &mut rows, most);
        let pages = lay_out_with(Vec::new(), notes, headers, rows, random(&mut seed, 40));
        for (n, page) in pages.iter().enumerate() {
            let at = format!("{round}, page {n}");
            overlap_nothing(page, &at);
            let (feet, text): (Vec<_>, Vec<_>) =
                page.shown.iter().filter(|s| s.text.len() > 5).partition(|s| s.text.starts_with('n'));
            let top = feet.iter().map(|s| s.y).fold(0.0, f32::max);
            assert!(text.iter().all(|s| s.y > top), "{at}: a footnote is over the rows");
            let has = |t: &str| text.iter().any(|s| s.text.starts_with(t));
            let repeats = pages_with(&pages, "h00c0l000").len() > 1;
            assert!(!repeats || !has("h00c0l000") || has("r"), "{at}: a header is alone");
        }
        for (name, count, ..) in cells.iter().filter(|c| c.0.starts_with('r')) {
            let on: Vec<_> = (0..*count).map(|i| pages_with(&pages, &format!("{name}{i:03}"))).collect();
            assert!(on.iter().all(|p| p.len() == 1) && on.is_sorted(), "{round}: {name}");
        }
        for (n, (cited, count)) in lines.iter().enumerate() {
            let on: Vec<_> = (0..*count).map(|i| pages_with(&pages, &format!("n{n:02}l{i:03}"))).collect();
            assert!(on.iter().all(|p| p.len() == 1) && on.is_sorted(), "{round}: footnote {n}");
            let (first, last) = (on[0][0], on[count - 1][0]);
            let cited = cited.iter().map(|line| pages_with(&pages, line)[0]).min().unwrap();
            assert!(first >= cited, "{round}: footnote {n} is before its mark");
            if most == 4 && (first, last) != (cited, cited) {
                // Only for a header to be whole, with the first row under it.
                let row = format!("r{headers:02}");
                let first = lines[n].0.iter().any(|line| line.starts_with('h') || line.starts_with(&row));
                assert!(first, "{round}: footnote {n} is apart from its mark");
                apart += 1;
            }
            noted += 1;
            long += usize::from(last > first);
        }
    }
    assert!(noted > 1000 && long > 20 && apart < 10, "{noted} {long} {apart}");
}
