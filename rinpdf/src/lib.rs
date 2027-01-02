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
//! Figures draw JPEG and PNG images, and charts their data as vectors. Formulas are typeset in STIX Two Math,
//! from their structure ([`doc::Math`]); one that couldn't be read is set
//! as written.

mod chart;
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
    /// What couldn't be laid out, in order. The pages lack it, so a PDF
    /// with any isn't the document.
    pub problems: Vec<Problem>,
}

/// Something no page can hold. Lengths are in points.
#[derive(Clone, Debug, PartialEq)]
pub enum Problem {
    /// The columns of the table with this `id` need more than the column of
    /// text is wide.
    TooWide { table: usize, need: f32, room: f32 },
    /// A line of a cell of the table with this `id`, by its row, the header
    /// first, and its column, is taller than a page.
    TooTall { table: usize, row: usize, column: usize, need: f32, room: f32 },
    /// A line of this footnote is taller than a page, or the line that first
    /// refers to it and its first ones together are.
    NoteTooTall { note: usize },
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

/// `chart` as SVG, laid out and drawn as in a PDF on `paper` with body
/// text `font_size` points high (11 if none), the same paths and glyphs.
/// It is as wide, in percent of what holds it, as it is of the page's
/// column, and its text and axes take the color of the text around it.
/// Its text is set in `font`, the document's family, or else in STIX Two
/// Text; it fails only on that font, as a PDF would.
pub fn chart_svg(
    chart: &doc::Chart,
    paper: doc::Paper,
    font_size: Option<f32>,
    font: Option<&doc::Family>,
) -> Result<String, FontError> {
    svg::chart(chart, paper, font_size, font)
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
        let cell = |content| Cell::Own { content, columns: 1, rows: 1 };
        let table = Table {
            id: 0,
            aligns: vec![Align::Left, Align::Right],
            headers: 1,
            rows: vec![vec![cell(text("a")), cell(text("b"))], vec![cell(text("1")), cell(vec![])]],
            caption: text("Table 1: Caption"),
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
            Block::Chart { chart: sales(Some(Length::Points(100.0))), caption: text("Figure 2: Sales") },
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

    fn sales(width: Option<Length>) -> Chart {
        let series = |mark, label: &str, color, values: &[Option<f64>]| Series {
            mark,
            label: label.into(),
            color,
            values: values.to_vec(),
        };
        Chart {
            plot: Plot::Cartesian {
                categories: vec!["Jan".into(), "Feb".into()],
                series: vec![
                    series(Mark::Bar, "Revenue", None, &[Some(3.0), Some(5.0)]),
                    series(Mark::Line, "Costs", Some([200, 0, 0]), &[Some(2.0), None]),
                ],
                xlabel: Some("Month".into()),
                ylabel: Some("EUR".into()),
            },
            width,
            height: None,
        }
    }

    #[test]
    fn a_chart_is_drawn_with_vectors_and_text() {
        let chart = Block::Chart { chart: sales(None), caption: text("Figure 1: Sales") };
        let out = pdf(&Document { blocks: vec![chart], ..Document::default() }).unwrap();
        let content = streams(&out.bytes);
        assert!(content.contains("0.16 0.5 0.88 rg"), "the bars in the first color: {content}");
        // The line's one point is a dot, a circle of curves, in its own color.
        assert!(content.contains("0.78 0 0 rg") && content.contains(" c "), "{content}");
        assert!(content.contains("0.85 0.85 0.85 RG"), "the grid's lines");
        assert!(content.contains("q 0 1 -1 0 "), "the y axis' title reads upwards");
        assert!(out.missing.is_empty());
    }

    #[test]
    fn a_charts_svg_is_its_layouts_paths_and_glyphs() {
        let svg = chart_svg(&sales(None), Paper::A4, None, None).unwrap();
        assert!(svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100%\""), "{svg}");
        // A path for each of the layout's, and each glyph of its text.
        let fonts = font::Fonts::default();
        let drawing = chart::draw(&fonts, &sales(None), (595.28, 841.89), 11.0);
        let glyphs: usize = drawing
            .items
            .iter()
            .map(|i| match i {
                chart::Item::Text { text, .. } => text.chars().filter(|c| !c.is_whitespace()).count(),
                _ => 1,
            })
            .sum();
        assert_eq!(svg.matches("<path ").count(), glyphs, "{svg}");
        assert!(svg.contains("fill=\"#2a7fe0\"") && svg.contains("fill=\"#c80000\""), "{svg}");
        assert!(svg.contains("stroke=\"currentColor\" stroke-width=\"0.5\" stroke-opacity=\"0.15\""), "{svg}");
        assert!(svg.contains("<g transform=\"rotate(-90 "), "the y axis' title reads upwards");
        let half = chart_svg(&sales(Some(Length::Percent(50.0))), Paper::A4, None, None).unwrap();
        assert!(half.contains(" width=\"50%\""), "{half}");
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
