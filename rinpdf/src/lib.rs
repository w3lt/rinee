//! rinpdf: writes Rin documents as PDF.
//!
//! It depends on nothing but rinc, which parses the Rin and has no
//! dependencies itself. Text is set in PDF's standard Times and Courier, so
//! no font is embedded; they hold the characters of Windows-1252, and others
//! show as `?`. Images and Rin math are not drawn yet: a figure shows its
//! path and caption, and a formula is set as written.

mod font;
mod layout;
mod pdf;

/// The PDF of the Rin document `source`.
pub fn pdf(source: &str) -> Vec<u8> {
    let doc = rinc::parse(&source.replace("\r\n", "\n"));
    layout::document(&doc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_document_is_one_blank_page() {
        let pdf = pdf("");
        assert!(pdf.starts_with(b"%PDF-1.7\n"));
        assert!(pdf.ends_with(b"%%EOF\n"));
        assert_eq!(pdf.windows(10).filter(|w| w == b"/Type /Pag").count(), 2);
    }

    #[test]
    fn writes_every_kind_of_block() {
        let src = "---\ntitle: All\npaper: us-letter\n---\n# Head {#h}\n\nSee @h and @nowhere[^n].\n\n\
                   ![A cat](cat.png)\n\n```rust\nfn main() {}\n```\n\n$$\nx^2\n$$ {#eq}\n\n> quoted\n\n\
                   1. one\n2. [x] two\n\nTerm\n: meaning\n\n| a | b |\n|---|--:|\n| 1 | < |\n: Caption\n\n\
                   ::: note Title\ninside\n:::\n\n---\n\n\\newpage\n\n[^n]: A note.\n";
        let pdf = pdf(src);
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/MediaBox [0 0 612 792]"));
        assert!(text.contains("/Count 2"), "the page break starts a second page");
        assert!(pdf.ends_with(b"%%EOF\n"));
    }

    #[test]
    fn long_text_flows_onto_more_pages() {
        let src = "word ".repeat(20_000);
        let text = String::from_utf8_lossy(&pdf(&src)).into_owned();
        let pages: usize = text.split("/Count ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
        assert!(pages > 10, "{pages} pages");
    }
}
