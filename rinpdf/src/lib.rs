//! rinpdf: writes documents as PDF.
//!
//! It sets a [`doc::Document`]: blocks of styled text, numbered and
//! resolved by whatever read the source (rinee-core, for Rin). Text is set
//! in STIX Two Text and Noto Sans Mono, bundled with rinpdf, or in a font
//! the document brings, shaped and kerned; Noto Serif CJK sets the Chinese,
//! Japanese and Korean they lack. A PDF embeds the glyphs it uses; a
//! character no font has shows as a box, and [`Pdf::missing`] says which.
//! rinpdf finds no fonts itself: the
//! caller reads the files.
//! Figures draw JPEG and PNG images. Formulas are typeset in STIX Two Math,
//! from their structure ([`doc::Math`]); one that couldn't be read is set
//! as written.

pub mod doc;
mod font;
mod image;
mod layout;
mod math;
mod pdf;
mod svg;

pub use font::FontError;

/// A document written as PDF.
#[derive(Debug)]
pub struct Pdf {
    pub bytes: Vec<u8>,
    /// The characters no font has, each shown as a box, in the order they
    /// first appear.
    pub missing: Vec<char>,
}

/// The PDF of `doc`; it fails only on the document's own font.
pub fn pdf(doc: &doc::Document) -> Result<Pdf, FontError> {
    layout::document(doc)
}

/// Whether rinpdf can draw the image in `data`: a JPEG or PNG it reads.
pub fn can_draw(data: &[u8]) -> bool {
    image::read(data).is_some()
}

/// The size in pixels, wide then high, of the image in `data`, from its
/// header: `None` unless it is a JPEG or PNG, as [`can_draw`] reads.
pub fn image_size(data: &[u8]) -> Option<(u32, u32)> {
    image::size(data)
}

/// `math` as SVG, set and drawn as in a PDF: in display style, or in a
/// line of text. It is sized in `em`s of the text around it, sits on its
/// baseline and takes its color. Its text is set in `font`, the document's
/// family, or else in STIX Two Text; it fails only on that font, as a PDF
/// would.
pub fn formula_svg(math: &doc::Math, display: bool, font: Option<&doc::Family>) -> Result<String, FontError> {
    svg::formula(math, display, font)
}

#[cfg(test)]
mod tests {
    use super::doc::*;
    use super::*;

    /// Every stream in `pdf`, uncompressed.
    fn streams(pdf: &[u8]) -> String {
        let mut out = String::new();
        let mut rest = pdf;
        while let Some(at) = rest.windows(10).position(|w| w == b">>\nstream\n") {
            let head = String::from_utf8_lossy(&rest[..at]);
            let length: usize = head.rsplit("/Length ").next().unwrap().split(' ').next().unwrap().parse().unwrap();
            let data = &rest[at + 10..at + 10 + length];
            out += &String::from_utf8_lossy(&miniz_oxide::inflate::decompress_to_vec_zlib(data).unwrap());
            rest = &rest[at + 10 + length..];
        }
        out
    }

    fn text(t: &str) -> Vec<Inline> {
        vec![Inline::Text(t.into())]
    }

    #[test]
    fn an_empty_document_is_one_blank_page() {
        let pdf = pdf(&Document::default()).unwrap().bytes;
        assert!(pdf.starts_with(b"%PDF-1.7\n"));
        assert!(pdf.ends_with(b"%%EOF\n"));
        assert_eq!(pdf.windows(10).filter(|w| w == b"/Type /Pag").count(), 2);
    }

    #[test]
    fn writes_every_kind_of_block() {
        let table = Table {
            aligns: vec![Align::Left, Align::Right],
            header: vec![text("a"), text("b")],
            rows: vec![vec![text("1"), vec![]]],
            caption: Some(text("Table 1: Caption")),
        };
        let blocks = vec![
            Block::Heading { level: 1, content: text("Head") },
            Block::Paragraph(vec![
                Inline::Strong(text("bold")),
                Inline::Link { url: "https://example.com".into(), children: text("link") },
                Inline::Note(1),
            ]),
            Block::Figure {
                path: "cat.png".into(),
                image: None,
                width: None,
                height: None,
                caption: text("Figure 1: A cat"),
            },
            Block::Code("fn main() {}".into()),
            Block::Math { formula: Formula::Written("x^2".into()), number: Some("(1)".into()) },
            Block::Quote(vec![Block::Paragraph(text("quoted"))]),
            Block::List { tight: true, items: vec![("1.".into(), vec![Block::Paragraph(text("one"))])] },
            Block::Definitions(vec![(text("Term"), vec![vec![Block::Paragraph(text("meaning"))]])]),
            Block::Table(table),
            Block::Callout {
                heading: text("Note"),
                blocks: vec![Block::Paragraph(text("inside"))],
                bar: [37, 99, 235],
                background: Some([238, 243, 253]),
            },
            Block::Rule,
            Block::PageBreak,
        ];
        let doc = Document {
            title: Some("All".into()),
            paper: Paper::Letter,
            blocks,
            notes: vec![vec![Block::Paragraph(text("A note."))]],
            ..Document::default()
        };
        let pdf = pdf(&doc).unwrap().bytes;
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/MediaBox [0 0 612 792]"));
        assert!(text.contains("/Count 2"), "the page break starts a second page");
        assert!(text.contains("/URI <68747470"), "the link is clickable");
    }

    #[test]
    fn embeds_the_glyphs_it_uses_and_their_text() {
        let doc = Document { blocks: vec![Block::Paragraph(text("Tiếng Việt"))], ..Document::default() };
        let bytes = pdf(&doc).unwrap().bytes;
        let pdf = String::from_utf8_lossy(&bytes).into_owned();
        assert_eq!(pdf.matches("/FontFile2").count(), 1, "the text and page number are in one face");
        assert!(pdf.contains("+STIXTwoText-Regular /Encoding /Identity-H"));
        assert!(streams(&bytes).contains("<1EBF>"), "ế copies as itself");
    }

    #[test]
    fn says_which_characters_no_font_has() {
        let doc = Document {
            blocks: vec![Block::Paragraph(text("A 🦀, 日本 and ب, then 🦀 again")), Block::Code("x = ب".into())],
            ..Document::default()
        };
        assert_eq!(pdf(&doc).unwrap().missing, ['🦀', 'ب'], "each once, in order; CJK has a fallback");
        let plain = Document {
            blocks: vec![Block::Paragraph(text("Tiếng Việt, Ελληνικά"))], ..Document::default()
        };
        assert!(pdf(&plain).unwrap().missing.is_empty());
    }

    #[test]
    fn its_headings_are_the_outline() {
        let heading = |level, t: &str| Block::Heading { level, content: vec![Inline::Strong(text(t))] };
        let doc = Document { blocks: vec![heading(1, "One"), heading(2, "Two")], ..Document::default() };
        let pdf = String::from_utf8_lossy(&pdf(&doc).unwrap().bytes).into_owned();
        assert!(pdf.contains("/Type /Outlines /First"));
        assert!(pdf.contains("/Title <FEFF004F006E0065>"), "One, without its bold");
    }

    #[test]
    fn references_and_note_numbers_link_to_their_place() {
        let doc = Document {
            blocks: vec![
                Block::Paragraph(vec![
                    Inline::Ref { target: "later".into(), children: text("Later") },
                    Inline::Note(1),
                    Inline::Ref { target: "nowhere".into(), children: text("lost") },
                ]),
                Block::PageBreak,
                Block::Anchor("later".into()),
                Block::Heading { level: 1, content: text("2 Later") },
            ],
            notes: vec![vec![Block::Paragraph(text("A note."))]],
            ..Document::default()
        };
        let pdf = String::from_utf8_lossy(&pdf(&doc).unwrap().bytes).into_owned();
        let dests: Vec<&str> = pdf.match_indices("/Dest [").map(|(i, _)| &pdf[i..i + 12]).collect();
        // The heading's bookmark, the reference and the note number; the
        // reference to nothing is no link.
        assert_eq!(pdf.matches("/Subtype /Link").count(), 2, "{dests:?}");
        assert_eq!(dests.len(), 3, "{dests:?}");
    }

    #[test]
    fn the_font_size_sets_the_text_and_what_goes_with_it() {
        let blocks = vec![
            Block::Heading { level: 1, content: text("One") },
            Block::Paragraph(text("Text.")),
            Block::Code("code".into()),
        ];
        let doc = Document { font_size: Some(22.0), blocks, ..Document::default() };
        let content = streams(&pdf(&doc).unwrap().bytes);
        // The text, a first-level heading and code, twice their usual size.
        for size in [" 22 Tf", " 36 Tf", " 18 Tf"] {
            assert!(content.contains(size), "{size}");
        }
        assert!(!content.contains(" 11 Tf"));
    }

    #[test]
    fn the_abstract_goes_under_the_title() {
        let doc = Document {
            title: Some("T".into()),
            abstract_: Some(("Résumé".into(), text("Briefly."))),
            blocks: vec![Block::Paragraph(text("Body."))],
            ..Document::default()
        };
        let content = streams(&pdf(&doc).unwrap().bytes);
        // The title, the heading (bold), its text (smaller), then the body.
        let sizes: Vec<&str> =
            content.match_indices(" Tf").map(|(i, _)| &content[content[..i].rfind('/').unwrap()..i]).collect();
        assert_eq!(&sizes[..4], ["/F2 20", "/F2 11", "/F1 10.12", "/F1 11"]);
    }

    #[test]
    fn the_contents_list_the_headings_and_link_to_them() {
        let heading = |level, s: &str| Block::Heading { level, content: text(s) };
        let doc = Document {
            toc: Some("Contents".into()),
            blocks: vec![heading(1, "One"), heading(2, "Two"), Block::PageBreak, heading(1, "Three")],
            ..Document::default()
        };
        let pdf = String::from_utf8_lossy(&pdf(&doc).unwrap().bytes).into_owned();
        // The contents' page, then the text's two.
        assert!(pdf.contains("/Type /Pages /Kids [") && pdf.contains("/Count 3 >>"));
        // Its three entries, linking to the headings; the outline's marks.
        let links = pdf.matches("/Subtype /Link").count();
        assert_eq!(links, 3);
    }

    fn family(regular: Option<&'static [u8]>) -> Family {
        let file = |data: &[u8]| FaceFile { data: std::sync::Arc::new(data.to_vec()), index: 0 };
        Family { name: "Mono".into(), regular: regular.map(file), ..Family::default() }
    }

    #[test]
    fn formulas_are_typeset_in_stix_two_math() {
        let x = Math::Atom { text: "x".into(), class: Class::Ordinary, variant: Variant::Italic };
        let doc = Document {
            blocks: vec![
                Block::Paragraph(vec![Inline::Text("Let ".into()), Inline::Math(Formula::Set(x.clone()))]),
                Block::Math { formula: Formula::Set(x), number: None },
            ],
            ..Default::default()
        };
        let pdf = pdf(&doc).unwrap().bytes;
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("+STIXTwoMath-Regular"), "the math font is embedded");
        assert_eq!(streams(&pdf).matches("/F8 11 Tf").count(), 2, "inline and displayed, at the text's size");
    }

    #[test]
    fn sets_the_text_in_the_documents_own_font() {
        let mono = include_bytes!("../fonts/NotoSansMono-Regular.ttf");
        let doc = Document {
            font: Some(family(Some(mono))),
            blocks: vec![Block::Paragraph(text("Hi"))],
            ..Document::default()
        };
        let pdf = String::from_utf8_lossy(&pdf(&doc).unwrap().bytes).into_owned();
        assert!(pdf.contains("+NotoSansMono-Regular") && !pdf.contains("STIXTwoText"));
    }

    #[test]
    fn a_face_the_document_needs_and_its_font_lacks_fails() {
        let mono = include_bytes!("../fonts/NotoSansMono-Regular.ttf");
        let blocks = vec![Block::Heading { level: 1, content: text("Bold") }];
        let doc = Document { font: Some(family(Some(mono))), blocks, ..Document::default() };
        let err = pdf(&doc).unwrap_err();
        assert_eq!(err.to_string(), "The font “Mono” has no bold face, which the document uses.");
        // Page numbers are in the regular face.
        let doc = Document { font: Some(family(None)), ..Document::default() };
        assert!(matches!(pdf(&doc), Err(FontError::Missing { style: "regular", .. })));
    }

    #[test]
    fn a_font_that_cannot_be_read_fails() {
        let doc = Document { font: Some(family(Some(b"not a font"))), ..Document::default() };
        assert_eq!(pdf(&doc).unwrap_err().to_string(), "The regular face of the font “Mono” can't be read.");
    }

    #[test]
    fn a_font_that_reads_but_does_not_subset_fails() {
        // Noto Sans Mono with where its glyphs are past their table's end.
        let mut data = include_bytes!("../fonts/NotoSansMono-Regular.ttf").to_vec();
        let tables = usize::from(u16::from_be_bytes([data[4], data[5]]));
        let record = (0..tables).map(|i| 12 + 16 * i).find(|&r| &data[r..r + 4] == b"loca").unwrap();
        let at = |i: usize| u32::from_be_bytes(data[record + i..record + i + 4].try_into().unwrap()) as usize;
        let (offset, len) = (at(8), at(12));
        data[offset..offset + len].fill(0xff);
        let font = Some(family(Some(Box::leak(data.into_boxed_slice()))));
        let doc = Document { font, blocks: vec![Block::Paragraph(text("ab"))], ..Document::default() };
        assert_eq!(pdf(&doc).unwrap_err().to_string(), "The regular face of the font “Mono” can't be read.");
    }

    #[test]
    fn long_text_flows_onto_more_pages() {
        let doc = Document { blocks: vec![Block::Paragraph(text(&"word ".repeat(20_000)))], ..Document::default() };
        let text = String::from_utf8_lossy(&pdf(&doc).unwrap().bytes).into_owned();
        let pages: usize = text.split("/Count ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
        assert!(pages > 10, "{pages} pages");
    }
}
