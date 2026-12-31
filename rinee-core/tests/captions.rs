//! Captions of every kind, read back from the PDFs exported: what they
//! refer to, and their footnotes at the foot of their page.

mod read;

use rinee_core::csv::Unread;
use rinee_core::pdf::{PdfResources, to_pdf_with};

/// Real images, and a table of numbers.
struct Files;

impl PdfResources for Files {
    fn image(&self, url: &str) -> Option<Vec<u8>> {
        match url {
            "icon.png" => Some(include_bytes!("images/icon.png").to_vec()),
            "icon.jpg" => Some(include_bytes!("images/icon.jpg").to_vec()),
            _ => None,
        }
    }

    fn data(&self, path: &str, _: usize) -> Result<Vec<u8>, Unread> {
        if path == "a.csv" { Ok(b"x,v\n1,2\n2,3\n".to_vec()) } else { Err(Unread::Missing) }
    }
}

#[test]
fn every_caption_shows_what_it_refers_to_and_its_footnote_on_its_page() {
    let chart = |axis: &str, series: &str| {
        format!("@chart(\"a.csv\", {axis}=\"x\", caption=@format(TEXT)) LABEL\n{series}\n@end(chart)")
    };
    let blocks = [
        "@img(\"icon.png\", caption=@format(TEXT)) LABEL".to_owned(),
        "@img(\"icon.jpg\", caption=@format(TEXT)) LABEL".to_owned(),
        chart("x", "@bar(\"v\")"),
        chart("x", "@line(\"v\")"),
        chart("category", "@pie(\"v\")"),
        chart("x", "@scatter(\"v\")"),
        "@plot(xmin=0, xmax=1, caption=@format(TEXT)) LABEL\nf(x) = x\n@end(plot)".to_owned(),
        "@table(caption=@format(TEXT)) LABEL\n@header(a)\n@end(table)".to_owned(),
    ];
    // Each on a page of its own. It refers to itself, and so does its note.
    let mut src = String::from("@source(doe, type=book, title=\"Works\", year=2020)\n\n");
    for (i, block) in blocks.iter().enumerate() {
        let text = format!("Caption{i} of *@ref(it{i})*, @cite(doe)[^n{i}] too");
        let block = block.replace("TEXT", &text).replace("LABEL", &format!("{{#it{i}}}"));
        src += &format!("{block}\n\n[^n{i}]: Note{i} on @ref(it{i}).\n\n\\newpage\n\n");
    }
    src += "@references()\n";

    let exported = to_pdf_with(&rinc::analyze(src.as_str()), &Files).unwrap();
    assert!(exported.warnings.is_empty(), "{:?}", exported.warnings);
    let pages = read::pages(&exported.pdf);
    assert_eq!(pages.len(), blocks.len() + 1);
    let all: String = pages.iter().map(read::Page::text).collect();
    for (i, page) in pages[..blocks.len()].iter().enumerate() {
        let (n, text) = (i + 1, page.text());
        let name = if i == 7 { "Table 1".to_owned() } else { format!("Figure {n}") };
        let caption = format!("{name}: Caption{i} of {name}, [1]{n} too");
        assert!(text.contains(&caption), "{caption}: {text}");
        let note = format!("{n}.Note{i} on {name}.");
        assert!(text.ends_with(&note), "{note}: {text}");
        assert_eq!(all.matches(&format!("Note{i}")).count(), 1, "set once: {all}");
        // At the page's foot: under all the rest but the page's number.
        let at = page.shown.iter().position(|s| s.text.starts_with("Note")).unwrap();
        let rest = page.shown[..at - 1].iter().map(|s| s.y).filter(|&y| y > 50.0);
        assert!(page.shown[at].y < rest.fold(100.0, f32::min), "{:?}", page.shown);
        assert_eq!(page.images, usize::from(i < 2), "{text}");
    }
}
