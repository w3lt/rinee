//! Tables read back from the PDFs exported: that nothing in them is lost,
//! drawn twice or outside the page's margins.

mod read;

use read::Page;
use rinee_core::pdf::to_pdf;

/// The column and the lines' room of an A4 page, in points.
const COLUMN: (f32, f32) = (62.36, 595.28 - 62.36);
const LINES: (f32, f32) = (68.03, 841.89 - 68.03);

fn export(src: &str) -> Vec<Page> {
    let exported = to_pdf(&rinc::analyze(src)).unwrap_or_else(|e| panic!("{e:?}"));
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

fn table(columns: usize, row: &[String]) -> String {
    let line = |cells: Vec<String>| format!("| {} |\n", cells.join(" | "));
    line((0..columns).map(|c| format!("H{c}")).collect())
        + &line(vec!["---".into(); columns])
        + &row.chunks(columns).map(|r| line(r.to_vec())).collect::<String>()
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
    assert!(src[d.span.clone()].starts_with("| H0 | H1 |") && !src[d.span.clone()].contains('\n'), "{d:?}");
}

/// What a reader sees as one character is never torn, whatever makes it.
#[test]
fn words_break_between_whole_characters() {
    // Accents of their own code points, and Vietnamese letters with two.
    let accented = "e\u{301}o\u{302}\u{301}u\u{31b}\u{323}".repeat(40);
    let han = "表格里的汉字没有空格也要换行".repeat(2);
    let pages = export(&table(4, &[accented.clone(), han.clone(), "x".repeat(90), "right".into()]));
    let all = text(&pages);
    assert_eq!(all.matches('\u{301}').count(), 80);
    for page in &pages {
        assert!(page.shown.iter().all(|s| !s.text.starts_with(['\u{301}', '\u{302}', '\u{31b}', '\u{323}'])));
    }
    assert_eq!(all.matches('汉').count(), 2);
    assert_eq!(all.matches('x').count(), 90);
}

#[test]
fn a_wide_formula_and_a_callout_keep_a_table_in_the_column() {
    let sum = (0..12).map(|i| format!("x_{i}")).collect::<Vec<_>>().join(" + ");
    export(&table(3, &[format!("${sum}$"), "a few words that wrap beside it".into(), "z".repeat(60)]));
    let table = table(3, &["w".repeat(80), "b".into(), "c".into()]);
    export(&format!("@callout(note)\n{table}@end(callout)\n"));
}
