//! Word (.docx) export: the document as WordprocessingML in a zip package,
//! for readers who want a file they can edit in Word.
//!
//! Element order inside `w:pPr` and `w:rPr` follows the schema: Word
//! rejects files that get it wrong.

use std::collections::HashMap;
use std::fmt::Write;

use crate::ast::{Align, Block, BlockKind, Cell, ContainerKind, Document, Inline, InlineKind, Merge, Table};
use crate::color::Color;
use crate::quotes::{Quoter, Quotes};
use crate::refs::{Numbering, numbering};

/// What the Word export takes from outside the document. Without it,
/// formulas are written as their source and images as their alt text.
pub trait DocxResources {
    /// A formula (and whether it is displayed) as a Word equation,
    /// `<m:oMath>…</m:oMath>`.
    fn equation(&self, _math: &str, _display: bool) -> Option<String> {
        None
    }

    /// The image a document's URL names.
    fn image(&self, _url: &str) -> Option<DocxImage> {
        None
    }

    /// A Mermaid diagram, drawn as a picture.
    fn diagram(&self, _code: &str) -> Option<DocxImage> {
        None
    }
}

/// An image file to embed.
pub struct DocxImage {
    pub bytes: Vec<u8>,
    /// `png`, `jpeg` or `gif`.
    pub format: &'static str,
    /// Its size in pixels, shown at 96 per inch unless the document sets one.
    pub width: u32,
    pub height: u32,
}

struct NoResources;
impl DocxResources for NoResources {}

/// The document as a .docx file, its formulas as their source.
pub fn to_docx(doc: &Document) -> Vec<u8> {
    to_docx_with(doc, &NoResources)
}

/// The document as a .docx file, with what `res` provides.
pub fn to_docx_with(doc: &Document, res: &dyn DocxResources) -> Vec<u8> {
    let fm = doc.front_matter.as_ref();
    let get = |k: &str| fm.and_then(|f| f.get(k)).unwrap_or_default();
    let letter = matches!(get("paper").to_ascii_lowercase().as_str(), "us-letter" | "letter");
    let (width, height) = if letter { (12240, 15840) } else { (11906, 16838) };
    // In half points, as the PDF reads it.
    let size = fm
        .and_then(|f| f.get("fontsize"))
        .and_then(|s| s.trim().trim_end_matches("pt").trim().parse::<f64>().ok())
        .filter(|s| (6.0..=24.0).contains(s))
        .map_or(22, |s| (s * 2.0).round() as u32);
    let mut w = Writer {
        doc,
        font_size: size,
        res,
        images: Vec::new(),
        pictures: 0,
        text_width: width - 2 * 1247,
        numbering: numbering(doc),
        body: String::new(),
        lists: Vec::new(),
        links: Vec::new(),
        defs: HashMap::new(),
        footnotes: Vec::new(),
        in_note: false,
        quoter: Quoter::new(Quotes::for_lang("")),
        quotes: Quotes::for_lang(fm.and_then(|f| f.get("lang")).unwrap_or("")),
        inline_depth: 0,
    };
    w.collect(&doc.blocks);
    w.title_block(doc);
    // As the PDF reads it.
    if matches!(get("toc").trim().to_ascii_lowercase().as_str(), "true" | "yes" | "on" | "1") {
        w.toc(doc);
    }
    w.blocks(&doc.blocks, Context::default());
    let lang = fm.and_then(|f| f.get("lang")).unwrap_or("en");
    let document = format!(
        "{XML}<w:document xmlns:w=\"{W}\" xmlns:r=\"{R}\" xmlns:m=\"{M}\" xmlns:wp=\"{WP}\"><w:body>{}<w:sectPr><w:footerReference w:type=\"default\" r:id=\"rIdFooter\"/><w:pgSz w:w=\"{width}\" \
         w:h=\"{height}\"/><w:pgMar w:top=\"1361\" w:right=\"1247\" w:bottom=\"1361\" w:left=\"1247\" \
         w:header=\"708\" w:footer=\"708\" w:gutter=\"0\"/></w:sectPr></w:body></w:document>",
        w.body
    );
    let core = format!(
        "{XML}<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:title>{}</dc:title><dc:creator>{}</dc:creator>\
         </cp:coreProperties>",
        escape(&crate::outline::title(doc).unwrap_or_default()),
        escape(get("author"))
    );
    let (doc_rels, note_rels) = (document_rels(&w.links, &w.images, true), document_rels(&w.links, &w.images, false));
    let font = fm.and_then(|f| f.get("font")).map(str::trim).filter(|f| !f.is_empty()).unwrap_or("Calibri");
    let (notes, styles, lists) = (footnotes_part(&w.footnotes), styles(lang, font, size), numbering_part(&w.lists));
    let media: Vec<String> = w.images.iter().enumerate().map(|(i, (_, img))| media_name(i, img)).collect();
    let mut files: Vec<(&str, &[u8])> = vec![
        ("[Content_Types].xml", CONTENT_TYPES.as_bytes()),
        ("_rels/.rels", RELS.as_bytes()),
        ("docProps/core.xml", core.as_bytes()),
        ("word/_rels/document.xml.rels", doc_rels.as_bytes()),
        ("word/_rels/footnotes.xml.rels", note_rels.as_bytes()),
        ("word/footnotes.xml", notes.as_bytes()),
        ("word/styles.xml", styles.as_bytes()),
        ("word/numbering.xml", lists.as_bytes()),
        ("word/footer1.xml", FOOTER.as_bytes()),
        ("word/document.xml", document.as_bytes()),
    ];
    for (name, (_, img)) in media.iter().zip(&w.images) {
        files.push((name, &img.bytes));
    }
    zip(&files)
}

const XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const M: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";
const WP: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";

/// The page number, centered at the foot of every page as in the PDF.
const FOOTER: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<w:ftr xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:p><w:pPr><w:jc w:val=\"center\"/></w:pPr>\
<w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText xml:space=\"preserve\"> PAGE </w:instrText></w:r>\
<w:r><w:fldChar w:fldCharType=\"separate\"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType=\"end\"/></w:r>\
</w:p></w:ftr>";

/// Where image `i` is stored in the package.
fn media_name(i: usize, img: &DocxImage) -> String {
    format!("word/media/image{}.{}", i + 1, img.format)
}

const CONTENT_TYPES: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
<Default Extension=\"xml\" ContentType=\"application/xml\"/>\
<Default Extension=\"png\" ContentType=\"image/png\"/>\
<Default Extension=\"jpeg\" ContentType=\"image/jpeg\"/>\
<Default Extension=\"gif\" ContentType=\"image/gif\"/>\
<Override PartName=\"/word/document.xml\" \
ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>\
<Override PartName=\"/word/styles.xml\" \
ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/>\
<Override PartName=\"/word/footnotes.xml\" \
ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml\"/>\
<Override PartName=\"/word/footer1.xml\" \
ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml\"/>\
<Override PartName=\"/word/numbering.xml\" \
ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml\"/>\
<Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>\
</Types>";

const RELS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" \
Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" \
Target=\"word/document.xml\"/>\
<Relationship Id=\"rId2\" \
Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" \
Target=\"docProps/core.xml\"/>\
</Relationships>";

/// A part's relationships: each web link (`rIdL1`, `rIdL2`, …) and image
/// (`rIdI1`, …), and for the document itself its styles, numbering and
/// footnotes.
fn document_rels(links: &[String], images: &[(String, DocxImage)], main: bool) -> String {
    let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let mut s = format!("{XML}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">");
    if main {
        let _ = write!(
            s,
            "<Relationship Id=\"rIdStyles\" Type=\"{rel}/styles\" Target=\"styles.xml\"/>\
             <Relationship Id=\"rIdNumbering\" Type=\"{rel}/numbering\" Target=\"numbering.xml\"/>\
             <Relationship Id=\"rIdFootnotes\" Type=\"{rel}/footnotes\" Target=\"footnotes.xml\"/>\
             <Relationship Id=\"rIdFooter\" Type=\"{rel}/footer\" Target=\"footer1.xml\"/>"
        );
    }
    for (i, url) in links.iter().enumerate() {
        let _ = write!(
            s,
            "<Relationship Id=\"rIdL{}\" Type=\"{rel}/hyperlink\" Target=\"{}\" TargetMode=\"External\"/>",
            i + 1,
            escape(url)
        );
    }
    for (i, (_, img)) in images.iter().enumerate() {
        let target = media_name(i, img);
        let _ = write!(
            s,
            "<Relationship Id=\"rIdI{}\" Type=\"{rel}/image\" Target=\"{}\"/>",
            i + 1,
            target.trim_start_matches("word/")
        );
    }
    s.push_str("</Relationships>");
    s
}

/// The footnotes, after the two separators Word expects.
fn footnotes_part(notes: &[String]) -> String {
    let mut s = format!(
        "{XML}<w:footnotes xmlns:w=\"{W}\" xmlns:r=\"{R}\" xmlns:m=\"{M}\" xmlns:wp=\"{WP}\">\
         <w:footnote w:type=\"separator\" w:id=\"-1\"><w:p><w:pPr><w:spacing w:after=\"0\" w:line=\"240\" \
         w:lineRule=\"auto\"/></w:pPr><w:r><w:separator/></w:r></w:p></w:footnote>\
         <w:footnote w:type=\"continuationSeparator\" w:id=\"0\"><w:p><w:pPr><w:spacing w:after=\"0\" \
         w:line=\"240\" w:lineRule=\"auto\"/></w:pPr><w:r><w:continuationSeparator/></w:r></w:p></w:footnote>"
    );
    for (i, body) in notes.iter().enumerate() {
        let _ = write!(s, "<w:footnote w:id=\"{}\">{body}</w:footnote>", i + 1);
    }
    s.push_str("</w:footnotes>");
    s
}

/// Paragraph and character styles, named as Word names its own so its
/// navigation pane and table of contents pick the headings up.
/// The body is set in `font` at `size` half points.
fn styles(lang: &str, font: &str, size: u32) -> String {
    let font = escape(font);
    let mut s = format!(
        "{XML}<w:styles xmlns:w=\"{W}\"><w:docDefaults><w:rPrDefault><w:rPr>\
         <w:rFonts w:ascii=\"{font}\" w:hAnsi=\"{font}\" w:eastAsia=\"{font}\" w:cs=\"{font}\"/>\
         <w:sz w:val=\"{size}\"/><w:szCs w:val=\"{size}\"/><w:lang w:val=\"{}\"/></w:rPr></w:rPrDefault>\
         <w:pPrDefault><w:pPr><w:spacing w:after=\"160\" w:line=\"276\" w:lineRule=\"auto\"/></w:pPr>\
         </w:pPrDefault></w:docDefaults>\
         <w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/>\
         <w:qFormat/></w:style>",
        escape(lang)
    );
    let para = |s: &mut String, id: &str, name: &str, ppr: &str, rpr: &str| {
        let _ = write!(
            s,
            "<w:style w:type=\"paragraph\" w:styleId=\"{id}\"><w:name w:val=\"{name}\"/>\
             <w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:qFormat/><w:pPr>{ppr}</w:pPr>\
             <w:rPr>{rpr}</w:rPr></w:style>"
        );
    };
    para(&mut s, "Title", "Title", "<w:spacing w:after=\"80\"/>", "<w:sz w:val=\"52\"/><w:szCs w:val=\"52\"/>");
    para(
        &mut s,
        "Subtitle",
        "Subtitle",
        "<w:spacing w:after=\"240\"/>",
        "<w:color w:val=\"595959\"/><w:sz w:val=\"26\"/><w:szCs w:val=\"26\"/>",
    );
    para(
        &mut s,
        "AbstractHeading",
        "Abstract Heading",
        "<w:keepNext/><w:spacing w:before=\"120\" w:after=\"60\"/><w:ind w:left=\"567\" w:right=\"567\"/>",
        "<w:b/><w:bCs/>",
    );
    para(
        &mut s,
        "Abstract",
        "Abstract",
        "<w:spacing w:after=\"360\"/><w:ind w:left=\"567\" w:right=\"567\"/><w:jc w:val=\"both\"/>",
        // A point smaller than the body.
        &format!("<w:sz w:val=\"{0}\"/><w:szCs w:val=\"{0}\"/>", size.saturating_sub(2)),
    );
    for (level, size) in [(1, 32), (2, 28), (3, 26), (4, 24), (5, 22), (6, 22)] {
        para(
            &mut s,
            &format!("Heading{level}"),
            &format!("heading {level}"),
            &format!(
                "<w:keepNext/><w:keepLines/><w:spacing w:before=\"{}\" w:after=\"80\"/>\
                 <w:outlineLvl w:val=\"{}\"/>",
                if level == 1 { 360 } else { 240 },
                level - 1
            ),
            &format!("<w:b/><w:bCs/><w:sz w:val=\"{size}\"/><w:szCs w:val=\"{size}\"/>"),
        );
    }
    para(
        &mut s,
        "TOCHeading",
        "TOC Heading",
        "<w:keepNext/><w:spacing w:before=\"240\" w:after=\"120\"/>",
        "<w:b/><w:bCs/><w:sz w:val=\"28\"/><w:szCs w:val=\"28\"/>",
    );
    for level in 1..=6 {
        para(
            &mut s,
            &format!("TOC{level}"),
            &format!("toc {level}"),
            &format!("<w:spacing w:after=\"40\"/><w:ind w:left=\"{}\"/>", (level - 1) * 220),
            "",
        );
    }
    para(
        &mut s,
        "Quote",
        "Quote",
        "<w:pBdr><w:left w:val=\"single\" w:sz=\"18\" w:space=\"8\" w:color=\"D0D7DE\"/></w:pBdr>\
         <w:ind w:left=\"360\"/>",
        "<w:i/><w:iCs/><w:color w:val=\"404040\"/>",
    );
    para(
        &mut s,
        "FootnoteText",
        "footnote text",
        "<w:spacing w:after=\"0\" w:line=\"240\" w:lineRule=\"auto\"/>",
        "<w:sz w:val=\"18\"/><w:szCs w:val=\"18\"/>",
    );
    para(
        &mut s,
        "Caption",
        "Caption",
        "<w:spacing w:before=\"120\" w:after=\"80\"/>",
        "<w:color w:val=\"404040\"/><w:sz w:val=\"20\"/><w:szCs w:val=\"20\"/>",
    );
    para(
        &mut s,
        "Code",
        "Code",
        "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F4F4F2\"/><w:spacing w:after=\"0\" w:line=\"240\" \
         w:lineRule=\"auto\"/>",
        "<w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\" w:cs=\"Consolas\"/><w:sz w:val=\"19\"/>\
         <w:szCs w:val=\"19\"/>",
    );
    s.push_str(
        "<w:style w:type=\"character\" w:styleId=\"CodeChar\"><w:name w:val=\"Inline Code\"/><w:rPr>\
         <w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\" w:cs=\"Consolas\"/><w:sz w:val=\"20\"/>\
         <w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F4F4F2\"/></w:rPr></w:style>\
         <w:style w:type=\"character\" w:styleId=\"FootnoteReference\"><w:name w:val=\"footnote reference\"/>\
         <w:rPr><w:vertAlign w:val=\"superscript\"/></w:rPr></w:style>\
         <w:style w:type=\"character\" w:styleId=\"Hyperlink\"><w:name w:val=\"Hyperlink\"/><w:rPr>\
         <w:color w:val=\"1D4ED8\"/><w:u w:val=\"single\"/></w:rPr></w:style>\
         <w:style w:type=\"character\" w:styleId=\"MathChar\"><w:name w:val=\"Math\"/><w:rPr>\
         <w:rFonts w:ascii=\"Cambria Math\" w:hAnsi=\"Cambria Math\"/><w:i/></w:rPr></w:style>\
         </w:styles>",
    );
    s
}

/// Where blocks are being written: a quote's paragraphs take its style.
#[derive(Clone, Copy, Default)]
struct Context {
    quote: bool,
    /// Set by `<p align="…">`.
    align: Option<Align>,
    footnote: bool,
    /// How deep in lists.
    depth: usize,
    /// The list item this paragraph starts: its list's number and level.
    item: Option<(usize, usize)>,
    task: Option<bool>,
    tight: bool,
}

/// Run formatting, accumulated down the inline tree.
#[derive(Clone, Default)]
struct Fmt {
    style: Option<&'static str>,
    bold: bool,
    italic: bool,
    strike: bool,
    color: Option<String>,
    highlight: bool,
    underline: bool,
    /// A key: framed.
    boxed: bool,
    shade: Option<String>,
    /// `subscript` or `superscript`.
    vert: Option<&'static str>,
}

struct Writer<'a> {
    doc: &'a Document,
    res: &'a dyn DocxResources,
    /// Embedded images, by URL; the same image is stored once.
    images: Vec<(String, DocxImage)>,
    /// Drawings written so far.
    pictures: usize,
    /// Between the page margins, in twips.
    text_width: i32,
    /// The body's, in half points.
    font_size: u32,
    numbering: Numbering,
    body: String,
    /// Each list: whether it is ordered, its first number and its level.
    lists: Vec<(bool, u64, usize)>,
    /// Web links, by relationship number.
    links: Vec<String>,
    /// Footnote definitions, by name, wherever they are.
    defs: HashMap<&'a str, &'a [Block]>,
    /// Each footnote written, by number less one.
    footnotes: Vec<String>,
    /// Writing a footnote, where Word has no footnotes of its own (and a
    /// footnote citing itself would never end).
    in_note: bool,
    /// Quotes curled as in the PDF, a paragraph at a time.
    quoter: Quoter,
    quotes: Quotes,
    /// How deep in inline content: at 0 a new paragraph's text starts.
    inline_depth: usize,
}

/// Bullets or numbers for every level, one definition per list, so each
/// numbered list counts from its own start in every reader.
fn numbering_part(lists: &[(bool, u64, usize)]) -> String {
    let mut s = format!("{XML}<w:numbering xmlns:w=\"{W}\">");
    for (id, &(ordered, start, level)) in lists.iter().enumerate() {
        let _ = write!(s, "<w:abstractNum w:abstractNumId=\"{id}\"><w:multiLevelType w:val=\"multilevel\"/>");
        for lvl in 0..9 {
            let (fmt, text) = if ordered {
                ("decimal", format!("%{}.", lvl + 1))
            } else {
                ("bullet", ["•", "◦", "▪"][lvl % 3].to_owned())
            };
            let start = if ordered && lvl == level { start } else { 1 };
            let _ = write!(
                s,
                "<w:lvl w:ilvl=\"{lvl}\"><w:start w:val=\"{start}\"/><w:numFmt w:val=\"{fmt}\"/>\
                 <w:lvlText w:val=\"{text}\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"{}\" \
                 w:hanging=\"360\"/></w:pPr></w:lvl>",
                720 * (lvl + 1)
            );
        }
        s.push_str("</w:abstractNum>");
    }
    for id in 0..lists.len() {
        let _ = write!(s, "<w:num w:numId=\"{}\"><w:abstractNumId w:val=\"{id}\"/></w:num>", id + 1);
    }
    s.push_str("</w:numbering>");
    s
}

impl<'a> Writer<'a> {
    fn collect(&mut self, blocks: &'a [Block]) {
        for b in blocks {
            match &b.kind {
                BlockKind::Container { blocks, .. } | BlockKind::Quote(blocks) | BlockKind::Aligned { blocks, .. } => {
                    self.collect(blocks)
                }
                BlockKind::List(l) => {
                    for it in &l.items {
                        self.collect(&it.blocks);
                    }
                }
                BlockKind::DefList(items) => {
                    items.iter().flat_map(crate::ast::DefItem::parts).for_each(|bs| self.collect(bs))
                }
                BlockKind::FootnoteDef { id, blocks } => {
                    self.defs.entry(id).or_insert(blocks);
                }
                _ => {}
            }
        }
    }

    /// A footnote with `blocks` as its text, and its mark here. Each
    /// reference gets its own, as in the PDF.
    fn footnote(&mut self, blocks: &[Block]) {
        // The note's paragraphs quote on their own; the text around it goes on after.
        let depth = std::mem::take(&mut self.inline_depth);
        let quoter = self.quoter.clone();
        let outer = std::mem::take(&mut self.body);
        self.blocks(blocks, Context { footnote: true, ..Context::default() });
        let mut note = std::mem::replace(&mut self.body, outer);
        let mark = "<w:r><w:rPr><w:rStyle w:val=\"FootnoteReference\"/></w:rPr><w:footnoteRef/></w:r>\
                    <w:r><w:t xml:space=\"preserve\"> </w:t></w:r>";
        match note.find("<w:p>") {
            Some(at) => {
                let at = at + "<w:p>".len();
                let at = if note[at..].starts_with("<w:pPr>") {
                    at + note[at..].find("</w:pPr>").map_or(0, |e| e + "</w:pPr>".len())
                } else {
                    at
                };
                note.insert_str(at, mark);
            }
            None => note = format!("<w:p><w:pPr><w:pStyle w:val=\"FootnoteText\"/></w:pPr>{mark}</w:p>{note}"),
        }
        self.footnotes.push(note);
        (self.inline_depth, self.quoter) = (depth, quoter);
        let _ = write!(
            self.body,
            "<w:r><w:rPr><w:rStyle w:val=\"FootnoteReference\"/></w:rPr><w:footnoteReference w:id=\"{}\"/></w:r>",
            self.footnotes.len()
        );
    }

    fn title_block(&mut self, doc: &Document) {
        let Some(fm) = &doc.front_matter else { return };
        if let Some(t) = fm.get("title") {
            self.text_paragraph("Title", t);
        }
        let byline: Vec<&str> = ["subtitle", "author", "date"].iter().filter_map(|k| fm.get(k)).collect();
        if !byline.is_empty() {
            self.text_paragraph("Subtitle", &byline.join(" · "));
        }
        if let Some(a) = fm.get("abstract").map(str::trim).filter(|a| !a.is_empty()) {
            self.text_paragraph("AbstractHeading", crate::locale::of(doc).abstract_);
            self.text_paragraph("Abstract", a);
        }
    }

    /// Word's table of contents, its entries filled in and linking to the
    /// headings, so that it reads before Word updates it (adding the page
    /// numbers).
    fn toc(&mut self, doc: &Document) {
        let headings: Vec<(&Block, u8, &[Inline])> = doc
            .blocks
            .iter()
            .filter_map(|b| match &b.kind {
                BlockKind::Heading { level, content, .. } => Some((b, (*level).clamp(1, 6), content.as_slice())),
                _ => None,
            })
            .collect();
        if headings.is_empty() {
            return;
        }
        self.body.push_str(
            "<w:sdt><w:sdtPr><w:docPartObj><w:docPartGallery w:val=\"Table of Contents\"/><w:docPartUnique/>\
             </w:docPartObj></w:sdtPr><w:sdtContent>",
        );
        self.text_paragraph("TOCHeading", crate::locale::of(doc).outline);
        let last = headings.len() - 1;
        for (k, (b, level, content)) in headings.into_iter().enumerate() {
            let _ = write!(self.body, "<w:p><w:pPr><w:pStyle w:val=\"TOC{level}\"/></w:pPr>");
            if k == 0 {
                self.body.push_str(
                    "<w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText xml:space=\"preserve\"> \
                     TOC \\o \"1-6\" \\h \\z \\u </w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r>",
                );
            }
            let number = self.numbering.blocks.get(&b.span.start).map(|n| format!("{n} ")).unwrap_or_default();
            let _ = write!(self.body, "<w:hyperlink w:anchor=\"{}\" w:history=\"1\">", bookmark(b.span.start));
            run(&mut self.body, &format!("{number}{}", crate::ast::plain_text(content)), &Fmt::default());
            self.body.push_str("</w:hyperlink>");
            if k == last {
                self.body.push_str("<w:r><w:fldChar w:fldCharType=\"end\"/></w:r>");
            }
            self.body.push_str("</w:p>");
        }
        self.body.push_str("</w:sdtContent></w:sdt>");
    }

    fn text_paragraph(&mut self, style: &str, text: &str) {
        let _ = write!(self.body, "<w:p><w:pPr><w:pStyle w:val=\"{style}\"/></w:pPr>");
        run(&mut self.body, text, &Fmt::default());
        self.body.push_str("</w:p>");
    }

    fn blocks(&mut self, blocks: &[Block], cx: Context) {
        for (k, b) in blocks.iter().enumerate() {
            // A list item's number goes on its first paragraph only.
            let cx = if k == 0 { cx } else { Context { item: None, task: None, ..cx } };
            self.block(b, cx);
        }
    }

    /// Gives a list's last paragraph, if written tight, a paragraph's room
    /// below, so the text after the list doesn't touch it. A nested list
    /// ends inside its item, which goes on.
    fn end_tight(&mut self, start: usize, cx: Context) {
        if cx.depth > 0 {
            return;
        }
        let Some(p) = self.body[start..].rfind("<w:p>").map(|p| p + start) else { return };
        let Some(end) = self.body[p..].find("</w:pPr>").map(|e| e + p) else { return };
        if let Some(t) = self.body[p..end].find(TIGHT).map(|t| t + p) {
            self.body.replace_range(t..t + TIGHT.len(), "");
        }
    }

    fn block(&mut self, b: &Block, cx: Context) {
        let style = if cx.quote {
            Some("Quote")
        } else if cx.footnote {
            Some("FootnoteText")
        } else {
            None
        };
        match &b.kind {
            BlockKind::Paragraph(inl) => self.paragraph(style, inl, cx),
            BlockKind::Heading { level, content, align, .. } => {
                let style = format!("Heading{}", level.clamp(&1, &6));
                let jc = match align {
                    Align::None => String::new(),
                    a => format!("<w:jc w:val=\"{}\"/>", a.name()),
                };
                let _ = write!(self.body, "<w:p><w:pPr><w:pStyle w:val=\"{style}\"/>{jc}</w:pPr>");
                // A hidden bookmark, for `#anchor` links to go to.
                let id = b.span.start;
                let _ = write!(self.body, "<w:bookmarkStart w:id=\"{id}\" w:name=\"{}\"/>", bookmark(id));
                if let Some(n) = self.numbering.blocks.get(&b.span.start) {
                    run(&mut self.body, &format!("{n} "), &Fmt::default());
                }
                self.inlines(content, &Fmt::default());
                let _ = write!(self.body, "<w:bookmarkEnd w:id=\"{id}\"/></w:p>");
            }
            // A diagram, centered, as a picture; one that can't be drawn
            // stays code.
            BlockKind::CodeBlock { lang, code, .. }
                if let Some(drawing) = crate::diagram::is_diagram(lang).then(|| self.diagram(code)).flatten() =>
            {
                let _ = write!(self.body, "<w:p><w:pPr><w:jc w:val=\"center\"/></w:pPr>{drawing}</w:p>");
            }
            BlockKind::CodeBlock { code, .. } => {
                for line in code.trim_end_matches('\n').split('\n') {
                    self.text_paragraph("Code", line);
                }
                // Space after the block, as other paragraphs have.
                self.body.push_str("<w:p><w:pPr><w:pStyle w:val=\"Code\"/><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"auto\"/></w:pPr></w:p>");
            }
            BlockKind::MathBlock { math, .. } => {
                let number = self.numbering.blocks.get(&b.span.start);
                if let Some(eq) = self.res.equation(math, true) {
                    match number {
                        // Centered, its number at the right margin.
                        Some(n) => {
                            let _ = write!(
                                self.body,
                                "<w:p><w:pPr><w:tabs><w:tab w:val=\"center\" w:pos=\"{}\"/><w:tab w:val=\"right\" \
                                 w:pos=\"{}\"/></w:tabs></w:pPr><w:r><w:tab/></w:r>{eq}<w:r><w:tab/></w:r>",
                                self.text_width / 2,
                                self.text_width
                            );
                            run(&mut self.body, n, &Fmt::default());
                            self.body.push_str("</w:p>");
                        }
                        None => {
                            let _ = write!(self.body, "<w:p><m:oMathPara>{eq}</m:oMathPara></w:p>");
                        }
                    }
                    return;
                }
                self.body.push_str("<w:p><w:pPr><w:jc w:val=\"center\"/></w:pPr>");
                run(&mut self.body, math, &Fmt { style: Some("MathChar"), ..Fmt::default() });
                if let Some(n) = self.numbering.blocks.get(&b.span.start) {
                    run(&mut self.body, &format!("    {n}"), &Fmt::default());
                }
                self.body.push_str("</w:p>");
            }
            BlockKind::Quote(inner) => self.blocks(inner, Context { quote: true, ..cx }),
            BlockKind::Aligned { align: Align::None, blocks } => self.blocks(blocks, cx),
            BlockKind::Aligned { align, blocks } => self.blocks(blocks, Context { align: Some(*align), ..cx }),
            BlockKind::Container { kind, title, blocks, .. } => {
                // Named as in the PDF: "Theorem 2 (Title)", "Tip: Title". A
                // callout is a one-cell table, ruled at the left and tinted,
                // so what it holds (lists too) keeps its own indents.
                let callout = kind.is_callout().then_some(match kind {
                    ContainerKind::Note => "2563EB",
                    ContainerKind::Tip => "059669",
                    ContainerKind::Warning => "D97706",
                    ContainerKind::Caution => "DC2626",
                    ContainerKind::Details => "57606A",
                    _ => "7C3AED",
                });
                if let Some(color) = callout {
                    let fill = tint(color);
                    let _ = write!(
                        self.body,
                        "<w:tbl><w:tblPr><w:tblW w:w=\"5000\" w:type=\"pct\"/><w:tblBorders>\
                         <w:left w:val=\"single\" w:sz=\"24\" w:space=\"0\" w:color=\"{color}\"/></w:tblBorders>\
                         <w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{fill}\"/>\
                         <w:tblCellMar><w:top w:w=\"100\" w:type=\"dxa\"/><w:left w:w=\"200\" w:type=\"dxa\"/>\
                         <w:bottom w:w=\"0\" w:type=\"dxa\"/><w:right w:w=\"200\" w:type=\"dxa\"/></w:tblCellMar>\
                         </w:tblPr><w:tblGrid><w:gridCol/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w=\"5000\" w:type=\"pct\"/>\
                         <w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{fill}\"/></w:tcPr>"
                    );
                }
                let cell_props_end = callout.map(|_| self.body.len() - "</w:tcPr>".len());
                let _ = write!(self.body, "<w:p><w:pPr>{}</w:pPr>", paragraph_props(style, cx, true));
                let name = self.numbering.blocks.get(&b.span.start).cloned();
                let name = name.unwrap_or_else(|| kind.display_name().to_owned());
                if *kind == ContainerKind::Details && !title.is_empty() {
                    // Headed by its summary alone.
                    self.inlines(title, &Fmt { bold: true, ..Fmt::default() });
                } else {
                    run(&mut self.body, &name, &Fmt { bold: true, ..Fmt::default() });
                }
                if !title.is_empty() && *kind != ContainerKind::Details {
                    run(&mut self.body, if callout.is_some() { ": " } else { " (" }, &Fmt::default());
                    self.inlines(title, &Fmt::default());
                    if callout.is_none() {
                        run(&mut self.body, ")", &Fmt::default());
                    }
                }
                self.body.push_str("</w:p>");
                // Inside the box: its margins and border.
                let inset = if callout.is_some() { 460 } else { 0 };
                self.text_width -= inset;
                self.blocks(blocks, Context { item: None, task: None, ..cx });
                self.text_width += inset;
                if let Some(at) = cell_props_end
                    && self.body.ends_with(TABLE_END)
                {
                    // Readers drop the paragraph a cell ends with after a
                    // table, and the table would sit on the box's edge.
                    self.body.insert_str(at, "<w:tcMar><w:bottom w:w=\"160\" w:type=\"dxa\"/></w:tcMar>");
                }
                if callout.is_some() {
                    // Room below it, as a paragraph would have; and tables
                    // one after another Word would join into one. (A table
                    // ends with a paragraph of its own, as a cell must.)
                    self.body.push_str("</w:tc></w:tr></w:tbl>");
                    self.body.push_str(GAP);
                }
            }
            BlockKind::List(l) => {
                let start = self.body.len();
                self.lists.push((l.ordered, l.start, cx.depth));
                let id = self.lists.len();
                for item in &l.items {
                    for (j, b) in item.blocks.iter().enumerate() {
                        let first = j == 0;
                        // A task's box stands where its bullet would.
                        let bullet = first && !(item.task.is_some() && !l.ordered);
                        let inner = Context {
                            depth: cx.depth + 1,
                            item: bullet.then_some((id, cx.depth)),
                            task: if first { item.task } else { None },
                            tight: l.tight,
                            ..cx
                        };
                        self.block(b, inner);
                    }
                }
                self.end_tight(start, cx);
            }
            // The term in bold, kept with its definitions indented below it.
            BlockKind::DefList(items) => {
                let start = self.body.len();
                for it in items {
                    let ppr = paragraph_props(style, Context { item: None, task: None, tight: true, ..cx }, true);
                    let _ = write!(self.body, "<w:p><w:pPr>{ppr}</w:pPr>");
                    self.inlines(it.term_inlines(), &Fmt { bold: true, ..Fmt::default() });
                    self.body.push_str("</w:p>");
                    for d in &it.defs {
                        let tight = d.blocks.len() == 1;
                        self.blocks(&d.blocks, Context { depth: cx.depth + 1, item: None, task: None, tight, ..cx });
                    }
                }
                self.end_tight(start, cx);
            }
            BlockKind::Table(t) => self.table(t, self.numbering.blocks.get(&b.span.start).cloned()),
            // Until they have Word forms of their own: their text.
            BlockKind::Figure { image, .. } => {
                let InlineKind::Image { url, alt, title, attrs, .. } = &image.kind else { return };
                // The picture centered, its caption below as in the PDF.
                match self.picture(url, alt, title.as_deref(), attrs) {
                    Some(drawing) => {
                        let _ = write!(
                            self.body,
                            "<w:p><w:pPr><w:keepNext/><w:jc w:val=\"center\"/></w:pPr>{drawing}</w:p>"
                        );
                    }
                    None => self.text_paragraph("Normal", alt),
                }
                let number = self.numbering.blocks.get(&b.span.start).cloned();
                if number.is_some() || !alt.trim().is_empty() {
                    self.body.push_str("<w:p><w:pPr><w:pStyle w:val=\"Caption\"/><w:jc w:val=\"center\"/></w:pPr>");
                    if let Some(n) = &number {
                        let sep = if alt.trim().is_empty() { "" } else { ": " };
                        run(&mut self.body, &format!("{n}{sep}"), &Fmt { bold: true, ..Fmt::default() });
                    }
                    run(&mut self.body, alt, &Fmt::default());
                    self.body.push_str("</w:p>");
                }
            }
            BlockKind::ThematicBreak => self.body.push_str(
                "<w:p><w:pPr><w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"1\" \
                 w:color=\"D0D7DE\"/></w:pBdr></w:pPr></w:p>",
            ),
            BlockKind::PageBreak => self.body.push_str("<w:p><w:r><w:br w:type=\"page\"/></w:r></w:p>"),
            BlockKind::Contents => self.toc(self.doc),
            BlockKind::LinkDef { .. } | BlockKind::Comment => {}
            BlockKind::FootnoteDef { .. } => {}
        }
    }

    /// A Word table: rules above, below and under the header (which
    /// repeats on each page), merged cells, shaded cells, and the caption
    /// above it.
    fn table(&mut self, t: &Table, num: Option<String>) {
        if t.caption.is_some() || num.is_some() {
            self.body
                .push_str("<w:p><w:pPr><w:pStyle w:val=\"Caption\"/><w:keepNext/><w:jc w:val=\"center\"/></w:pPr>");
            if let Some(n) = &num {
                let sep = if t.caption.is_some() { ": " } else { "" };
                run(&mut self.body, &format!("{n}{sep}"), &Fmt { bold: true, ..Fmt::default() });
            }
            if let Some(c) = &t.caption {
                self.inlines(c, &Fmt::default());
            }
            self.body.push_str("</w:p>");
        }
        // Centered when a figure, with its caption, as in the PDF.
        let jc = if t.caption.is_some() || num.is_some() { "<w:jc w:val=\"center\"/>" } else { "" };
        let widths = column_widths(t, self.font_size, self.text_width);
        let total: i32 = widths.iter().sum();
        let rule = |side: &str, size: u8| {
            format!("<w:{side} w:val=\"single\" w:sz=\"{size}\" w:space=\"0\" w:color=\"000000\"/>")
        };
        let _ = write!(
            self.body,
            "<w:tbl><w:tblPr><w:tblW w:w=\"{total}\" w:type=\"dxa\"/>{jc}\
             <w:tblBorders>{}{}</w:tblBorders>\
             <w:tblCellMar><w:top w:w=\"60\" w:type=\"dxa\"/><w:left w:w=\"108\" w:type=\"dxa\"/>\
             <w:bottom w:w=\"60\" w:type=\"dxa\"/><w:right w:w=\"108\" w:type=\"dxa\"/></w:tblCellMar>\
             </w:tblPr><w:tblGrid>",
            rule("top", 8),
            rule("bottom", 8)
        );
        for w in &widths {
            let _ = write!(self.body, "<w:gridCol w:w=\"{w}\"/>");
        }
        self.body.push_str("</w:tblGrid>");
        let mut rows: Vec<&[Cell]> = vec![&t.header];
        rows.extend(t.rows.iter().map(Vec::as_slice));
        for (r, row) in rows.iter().enumerate() {
            let head = r == 0 && !t.headless;
            self.body.push_str("<w:tr>");
            if head {
                self.body.push_str("<w:trPr><w:tblHeader/></w:trPr>");
            }
            for (c, cell) in row.iter().enumerate() {
                if cell.merge == Merge::Left {
                    continue;
                }
                let span = 1 + row[c + 1..].iter().take_while(|x| x.merge == Merge::Left).count();
                // Spans down end at the header, as in the PDF.
                let origin = (0..=r).rev().find(|&o| rows[o].get(c).is_none_or(|x| x.merge != Merge::Up)).unwrap_or(r);
                let continues = cell.merge == Merge::Up && origin > 0;
                let starts = r > 0
                    && cell.merge != Merge::Up
                    && rows.get(r + 1).and_then(|n| n.get(c)).is_some_and(|x| x.merge == Merge::Up);
                let (fill, content) = cell_fill(&cell.content);
                let width: i32 = widths.iter().skip(c).take(span).sum();
                let mut tcpr = format!("<w:tcW w:w=\"{width}\" w:type=\"dxa\"/>");
                if span > 1 {
                    let _ = write!(tcpr, "<w:gridSpan w:val=\"{span}\"/>");
                }
                if continues {
                    tcpr.push_str("<w:vMerge/>");
                } else if starts {
                    tcpr.push_str("<w:vMerge w:val=\"restart\"/>");
                }
                if head {
                    let _ = write!(tcpr, "<w:tcBorders>{}</w:tcBorders>", rule("bottom", 4));
                }
                if let Some(f) = fill {
                    let _ =
                        write!(tcpr, "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{}\"/>", word_hex(&f.to_hex()));
                }
                let jc = match t.aligns.get(c) {
                    Some(Align::Center) => "center",
                    Some(Align::Right) => "right",
                    _ => "left",
                };
                let _ = write!(
                    self.body,
                    "<w:tc><w:tcPr>{tcpr}</w:tcPr><w:p><w:pPr><w:spacing w:after=\"0\"/><w:jc w:val=\"{jc}\"/>\
                     </w:pPr>"
                );
                if !continues && cell.merge != Merge::Up {
                    // Text on a dark fill is made light.
                    let color = fill.filter(|f| f.is_dark()).map(|_| word_hex(crate::color::LIGHT_TEXT));
                    self.inlines(content, &Fmt { bold: head, color, ..Fmt::default() });
                }
                self.body.push_str("</w:p></w:tc>");
            }
            self.body.push_str("</w:tr>");
        }
        // Word needs a paragraph between a table and what follows.
        self.body.push_str(TABLE_END);
    }

    /// A run holding the image `url` names, sized by the document's
    /// `width` and `height` and never wider than the text.
    fn picture(&mut self, url: &str, alt: &str, title: Option<&str>, attrs: &[(String, String)]) -> Option<String> {
        let index = match self.images.iter().position(|(u, _)| u == url) {
            Some(i) => i,
            None => {
                let img = self.res.image(url).filter(|i| i.width > 0 && i.height > 0)?;
                self.images.push((url.to_owned(), img));
                self.images.len() - 1
            }
        };
        Some(self.drawing(index, alt, title, attrs))
    }

    /// A run holding diagram `code`'s picture, at its own size.
    fn diagram(&mut self, code: &str) -> Option<String> {
        // Kept with the images, under a name no URL has.
        let key = format!("\0diagram {code}");
        let index = match self.images.iter().position(|(u, _)| *u == key) {
            Some(i) => i,
            None => {
                let img = self.res.diagram(code).filter(|i| i.width > 0 && i.height > 0)?;
                self.images.push((key, img));
                self.images.len() - 1
            }
        };
        Some(self.drawing(index, "Diagram", None, &[]))
    }

    /// The run drawing image `index`, `alt` its description and `title` its
    /// title, as Word's Alt Text keeps them.
    fn drawing(&mut self, index: usize, alt: &str, title: Option<&str>, attrs: &[(String, String)]) -> String {
        let img = &self.images[index].1;
        let full = i64::from(self.text_width) * 635;
        let attr = |k: &str| attrs.iter().find(|(a, _)| a == k).and_then(|(_, v)| length_emu(v, full));
        let (natural_w, natural_h) = (i64::from(img.width) * 9525, i64::from(img.height) * 9525);
        let (mut cx, mut cy) = match (attr("width"), attr("height")) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, w * natural_h / natural_w),
            (None, Some(h)) => (h * natural_w / natural_h, h),
            (None, None) => (natural_w, natural_h),
        };
        if cx > full {
            cy = cy * full / cx;
            cx = full;
        }
        // Each drawing needs its own id.
        self.pictures += 1;
        let id = self.pictures;
        format!(
            "<w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\"><wp:extent cx=\"{cx}\" \
             cy=\"{cy}\"/><wp:docPr id=\"{id}\" name=\"Picture {id}\" descr=\"{alt}\"{title}/>\
             <a:graphic xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\">\
             <a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\">\
             <pic:pic xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:nvPicPr>\
             <pic:cNvPr id=\"{id}\" name=\"Picture {id}\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill>\
             <a:blip r:embed=\"rIdI{}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm>\
             <a:off x=\"0\" y=\"0\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/>\
             </a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>",
            index + 1,
            alt = escape(alt),
            title = title.map(|t| format!(" title=\"{}\"", escape(t))).unwrap_or_default()
        )
    }

    fn paragraph(&mut self, style: Option<&str>, inl: &[Inline], cx: Context) {
        let ppr = paragraph_props(style, cx, false);
        self.body.push_str("<w:p>");
        if !ppr.is_empty() {
            let _ = write!(self.body, "<w:pPr>{ppr}</w:pPr>");
        }
        if let Some(done) = cx.task {
            let mark = if done { "☑" } else { "☐" };
            if cx.item.is_some() {
                // After a number.
                run(&mut self.body, &format!("{mark} "), &Fmt::default());
            } else {
                run(&mut self.body, mark, &Fmt::default());
                self.body.push_str("<w:r><w:tab/></w:r>");
            }
        }
        self.inlines(inl, &Fmt::default());
        self.body.push_str("</w:p>");
    }

    fn inlines(&mut self, inl: &[Inline], fmt: &Fmt) {
        if self.inline_depth == 0 {
            self.quoter = Quoter::new(self.quotes);
        }
        self.inline_depth += 1;
        for i in inl {
            self.inline(i, fmt);
        }
        self.inline_depth -= 1;
    }

    fn inline(&mut self, i: &Inline, fmt: &Fmt) {
        let with = |f: &dyn Fn(&mut Fmt)| {
            let mut f2 = fmt.clone();
            f(&mut f2);
            f2
        };
        // Formulas, pictures and notes stand as objects before what follows.
        if matches!(
            i.kind,
            InlineKind::Math { .. } | InlineKind::Image { .. } | InlineKind::Note { .. } | InlineKind::FootnoteRef(_)
        ) {
            self.quoter.skip(Some('\u{FFFC}'));
        }
        match &i.kind {
            InlineKind::Text(t) => {
                let t = self.quoter.text(t);
                run(&mut self.body, &t, fmt);
            }
            // An escaped quote stays straight.
            InlineKind::Escape(c) => {
                self.quoter.skip(Some(*c));
                run(&mut self.body, &c.to_string(), fmt);
            }
            InlineKind::Emoji(e) => {
                self.quoter.skip(e.chars().next_back());
                run(&mut self.body, e, fmt);
            }
            InlineKind::Comment | InlineKind::Anchor(_) | InlineKind::Tag => {}
            InlineKind::SoftBreak => {
                self.quoter.skip(Some(' '));
                run(&mut self.body, " ", fmt);
            }
            InlineKind::HardBreak => {
                self.quoter.skip(Some('\n'));
                self.body.push_str("<w:r><w:br/></w:r>");
            }
            InlineKind::Code { code, .. } => {
                self.quoter.skip(code.chars().last());
                run(&mut self.body, code, &with(&|f| f.style = Some("CodeChar")));
            }
            InlineKind::Math { math, .. } => match self.res.equation(math, false) {
                Some(eq) => self.body.push_str(&eq),
                None => run(&mut self.body, math, &with(&|f| f.style = Some("MathChar"))),
            },
            InlineKind::Emph(c) => self.inlines(c, &with(&|f| f.italic = true)),
            InlineKind::Strong(c) => self.inlines(c, &with(&|f| f.bold = true)),
            InlineKind::Strike(c) => self.inlines(c, &with(&|f| f.strike = true)),
            InlineKind::Highlight(c) => self.inlines(c, &with(&|f| f.highlight = true)),
            InlineKind::Underline(c) => self.inlines(c, &with(&|f| f.underline = true)),
            InlineKind::Kbd(c) => self.inlines(c, &with(&|f| f.boxed = true)),
            InlineKind::Sub(c) => self.inlines(c, &with(&|f| f.vert = Some("subscript"))),
            InlineKind::Sup(c) => self.inlines(c, &with(&|f| f.vert = Some("superscript"))),
            InlineKind::Color { color, background, children } => {
                let hex = word_hex(&color.to_hex());
                let f = if *background {
                    // Text on a dark background is made light.
                    let light = color.is_dark().then(|| word_hex(crate::color::LIGHT_TEXT));
                    with(&|f| {
                        f.shade = Some(hex.clone());
                        if light.is_some() {
                            f.color.clone_from(&light);
                        }
                    })
                } else {
                    with(&|f| f.color = Some(hex.clone()))
                };
                self.inlines(children, &f);
            }
            InlineKind::Link { url, title, children } => {
                let target = if url.starts_with('#') {
                    // The heading the editor goes to; text when there is none.
                    match crate::outline::anchor_target(self.doc, url) {
                        Some(at) => format!(" w:anchor=\"{}\"", bookmark(at)),
                        None => return self.inlines(children, fmt),
                    }
                } else {
                    self.links.push(url.clone());
                    format!(" r:id=\"rIdL{}\"", self.links.len())
                };
                // Word shows the title as the link's ScreenTip.
                let tip = title.as_ref().map(|t| format!(" w:tooltip=\"{}\"", escape(t))).unwrap_or_default();
                let _ = write!(self.body, "<w:hyperlink{target}{tip}>");
                let linked = if fmt.style.is_some() { fmt.clone() } else { with(&|f| f.style = Some("Hyperlink")) };
                self.inlines(children, &linked);
                self.body.push_str("</w:hyperlink>");
            }
            InlineKind::Image { url, alt, title, attrs, .. } => match self.picture(url, alt, title.as_deref(), attrs) {
                Some(drawing) => self.body.push_str(&drawing),
                None => run(&mut self.body, alt, fmt),
            },
            InlineKind::Ref(label) => {
                let text = self.numbering.targets.get(label).map_or_else(|| format!("@{label}"), |t| t.text.clone());
                self.quoter.skip(text.chars().last());
                run(&mut self.body, &text, fmt);
            }
            // Word has no footnotes in footnotes: one there is left out.
            InlineKind::Note { content, .. } if !self.in_note => {
                self.in_note = true;
                self.footnote(&[Block { kind: BlockKind::Paragraph(content.clone()), span: i.span.clone() }]);
                self.in_note = false;
            }
            InlineKind::Note { .. } => {}
            InlineKind::FootnoteRef(id) => {
                if let Some(blocks) = self.defs.get(id.as_str()).copied()
                    && !self.in_note
                {
                    self.in_note = true;
                    self.footnote(blocks);
                    self.in_note = false;
                }
            }
        }
    }
}

/// Column widths in twips, each as wide as its longest cell's text, as the
/// PDF sizes them. A table too wide for `page` keeps its narrow columns and
/// shares the rest among the wide ones, as a browser does.
fn column_widths(t: &Table, size: u32, page: i32) -> Vec<i32> {
    let cols = t.aligns.len().max(1);
    // About an average letter's width, with the cell's margins.
    let letter = size as i32 * 11 / 2;
    let mut widths = vec![2 * letter + 216; cols];
    for row in std::iter::once(&t.header).chain(&t.rows) {
        for (c, cell) in row.iter().enumerate().take(cols) {
            let spans = row.get(c + 1).is_some_and(|n| n.merge == Merge::Left);
            if cell.merge != Merge::None || spans {
                continue;
            }
            let text = crate::ast::plain_text(&cell.content).chars().count() as i32;
            widths[c] = widths[c].max(text * letter + 2 * letter + 216);
        }
    }
    let total: i32 = widths.iter().sum();
    if total > page {
        let fair = page / cols as i32;
        let narrow: i32 = widths.iter().filter(|&&w| w <= fair).sum();
        let wide = total - narrow;
        for w in widths.iter_mut().filter(|w| **w > fair) {
            *w = ((page - narrow) as i64 * *w as i64 / wide as i64) as i32;
        }
    }
    widths
}

/// A table's end, and the paragraph a cell or document needs after one.
const TABLE_END: &str = "</w:tbl><w:p><w:pPr><w:spacing w:after=\"0\"/></w:pPr></w:p>";

/// A tight list's spacing, kept off the paragraph that ends it.
const TIGHT: &str = "<w:spacing w:after=\"40\"/>";

/// A paragraph's properties where `cx` puts it, in schema order.
fn paragraph_props(style: Option<&str>, cx: Context, keep_next: bool) -> String {
    let mut ppr = String::new();
    if let Some(s) = style {
        let _ = write!(ppr, "<w:pStyle w:val=\"{s}\"/>");
    }
    if keep_next {
        ppr.push_str("<w:keepNext/>");
    }
    if let Some((id, level)) = cx.item {
        let _ = write!(ppr, "<w:numPr><w:ilvl w:val=\"{level}\"/><w:numId w:val=\"{id}\"/></w:numPr>");
    }
    if cx.tight {
        ppr.push_str(TIGHT);
    }
    if cx.item.is_none() && cx.depth > 0 {
        // A later paragraph of a list item, under its text; or a task, its
        // box hanging where the bullet would.
        let hang = if cx.task.is_some() { " w:hanging=\"360\"" } else { "" };
        let _ = write!(ppr, "<w:ind w:left=\"{}\"{hang}/>", 720 * cx.depth);
    }
    if let Some(a) = cx.align {
        let _ = write!(ppr, "<w:jc w:val=\"{}\"/>", a.name());
    }
    ppr
}

/// A short empty line, below a callout.
const GAP: &str =
    "<w:p><w:pPr><w:spacing w:before=\"0\" w:after=\"0\" w:line=\"120\" w:lineRule=\"exact\"/></w:pPr></w:p>";

/// `hex` (`RRGGBB`) at 7% on white: a callout's background.
fn tint(hex: &str) -> String {
    (0..3)
        .map(|i| {
            let c = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap_or(255);
            format!("{:02X}", (255.0 - 0.07 * f64::from(255 - c)).round() as u8)
        })
        .collect()
}

/// A length the document gives (`60%` of `full`, `5cm`, `2in`, `120pt`,
/// `40mm`, `2em`, or pixels), in EMU.
fn length_emu(v: &str, full: i64) -> Option<i64> {
    let v = v.trim();
    let units: [(&str, f64); 6] =
        [("%", 0.0), ("cm", 360_000.0), ("mm", 36_000.0), ("in", 914_400.0), ("pt", 12_700.0), ("em", 139_700.0)];
    let (n, per) = units
        .iter()
        .find_map(|(u, per)| v.strip_suffix(u).map(|n| (n, *per)))
        .unwrap_or((v.strip_suffix("px").unwrap_or(v), 9525.0));
    let n: f64 = n.trim().parse().ok().filter(|n: &f64| n.is_finite() && *n > 0.0)?;
    let emu = if per == 0.0 { n / 100.0 * full as f64 } else { n * per };
    Some(emu.round() as i64)
}

/// The hidden bookmark on the heading starting at `at`.
fn bookmark(at: usize) -> String {
    format!("_h{at}")
}

/// A cell whose content is all one background color: that color as the
/// cell's fill, and what it colors.
fn cell_fill(content: &[Inline]) -> (Option<Color>, &[Inline]) {
    let non_space: Vec<&Inline> =
        content.iter().filter(|i| !matches!(&i.kind, InlineKind::Text(t) if t.trim().is_empty())).collect();
    if let [Inline { kind: InlineKind::Color { color, background: true, children }, .. }] = non_space.as_slice() {
        return (Some(*color), children);
    }
    (None, content)
}

/// A color as Word writes it: hex digits in upper case, no `#`.
fn word_hex(hex: &str) -> String {
    hex.trim_start_matches('#').to_ascii_uppercase()
}

/// A run of `text` formatted as `fmt`.
fn run(out: &mut String, text: &str, fmt: &Fmt) {
    if text.is_empty() {
        return;
    }
    out.push_str("<w:r>");
    let mut props = String::new();
    if let Some(s) = fmt.style {
        let _ = write!(props, "<w:rStyle w:val=\"{s}\"/>");
    }
    if fmt.bold {
        props.push_str("<w:b/><w:bCs/>");
    }
    if fmt.italic {
        props.push_str("<w:i/><w:iCs/>");
    }
    if fmt.strike {
        props.push_str("<w:strike/>");
    }
    if let Some(c) = &fmt.color {
        let _ = write!(props, "<w:color w:val=\"{c}\"/>");
    }
    if fmt.highlight {
        props.push_str("<w:highlight w:val=\"yellow\"/>");
    }
    // After the highlight and before the shading, as Word's schema orders them.
    if fmt.underline {
        props.push_str("<w:u w:val=\"single\"/>");
    }
    if fmt.boxed {
        props.push_str("<w:bdr w:val=\"single\" w:sz=\"4\" w:space=\"1\" w:color=\"A0A0A0\"/>");
    }
    if let Some(c) = &fmt.shade {
        let _ = write!(props, "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{c}\"/>");
    }
    if let Some(v) = fmt.vert {
        let _ = write!(props, "<w:vertAlign w:val=\"{v}\"/>");
    }
    if !props.is_empty() {
        let _ = write!(out, "<w:rPr>{props}</w:rPr>");
    }
    let _ = write!(out, "<w:t xml:space=\"preserve\">{}</w:t></w:r>", escape(text));
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            // Characters XML 1.0 can't hold.
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}

/// A zip archive of `files`, stored without compression (which every
/// reader of .docx files accepts).
fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in files {
        let crc = crc32(data);
        let offset = out.len() as u32;
        let size = data.len() as u32;
        let name_len = name.len() as u16;
        // Local header: signature, version 2.0, UTF-8 names, stored, 1980-01-01.
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        for v in [20u16, 0x0800, 0, 0, 0x0021] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for v in [crc, size, size] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        for v in [20u16, 20, 0x0800, 0, 0, 0x0021] {
            central.extend_from_slice(&v.to_le_bytes());
        }
        for v in [crc, size, size] {
            central.extend_from_slice(&v.to_le_bytes());
        }
        for v in [name_len, 0, 0, 0, 0] {
            central.extend_from_slice(&v.to_le_bytes());
        }
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let central_offset = out.len() as u32;
    let central_size = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    let n = files.len() as u16;
    for v in [0u16, 0, n, n] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&central_size.to_le_bytes());
    out.extend_from_slice(&central_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (i, slot) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 == 1 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
        *slot = c;
    }
    !data.iter().fold(!0u32, |c, &b| table[((c ^ u32::from(b)) & 0xff) as usize] ^ (c >> 8))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    /// The files of a stored zip, checking each one's CRC.
    fn unzip(z: &[u8]) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let mut i = 0;
        while z[i..].starts_with(&0x0403_4b50u32.to_le_bytes()) {
            let u32_at = |o: usize| u32::from_le_bytes(z[o..o + 4].try_into().unwrap());
            let u16_at = |o: usize| usize::from(u16::from_le_bytes(z[o..o + 2].try_into().unwrap()));
            let (crc, size, name_len) = (u32_at(i + 14), u32_at(i + 18) as usize, u16_at(i + 26));
            let name = String::from_utf8(z[i + 30..i + 30 + name_len].to_vec()).unwrap();
            let data = &z[i + 30 + name_len..i + 30 + name_len + size];
            assert_eq!(crc32(data), crc, "{name}");
            out.push((name, String::from_utf8_lossy(data).into_owned()));
            i += 30 + name_len + size;
        }
        assert!(z[i..].starts_with(&0x0201_4b50u32.to_le_bytes()));
        out
    }

    fn document(md: &str) -> String {
        part_of(md, "word/document.xml")
    }

    fn part_of(md: &str, name: &str) -> String {
        unzip(&to_docx(&parse(md))).into_iter().find(|(n, _)| n == name).unwrap().1
    }

    #[test]
    fn crc_matches_the_standard() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn the_title_is_the_front_matter_or_first_heading() {
        let core = |src: &str| {
            let files = unzip(&to_docx(&parse(src)));
            files.into_iter().find(|(n, _)| n == "docProps/core.xml").unwrap().1
        };
        assert!(core("---\ntitle: Q4\n---\n# Intro").contains("<dc:title>Q4</dc:title>"));
        assert!(core("Text\n\n# Plan & *Budget*").contains("<dc:title>Plan &amp; Budget</dc:title>"));
        assert!(core("Text").contains("<dc:title></dc:title>"));
    }

    #[test]
    fn the_package_has_what_word_needs() {
        let names: Vec<String> = unzip(&to_docx(&parse("Hi"))).into_iter().map(|(n, _)| n).collect();
        assert_eq!(
            names,
            [
                "[Content_Types].xml",
                "_rels/.rels",
                "docProps/core.xml",
                "word/_rels/document.xml.rels",
                "word/_rels/footnotes.xml.rels",
                "word/footnotes.xml",
                "word/styles.xml",
                "word/numbering.xml",
                "word/footer1.xml",
                "word/document.xml"
            ]
        );
        // Pages are numbered at the foot, as in the PDF.
        let part = |name: &str| part_of("Hi", name);
        assert!(part("word/footer1.xml").contains("<w:instrText xml:space=\"preserve\"> PAGE </w:instrText>"));
        assert!(
            part("word/document.xml")
                .contains("<w:sectPr><w:footerReference w:type=\"default\" r:id=\"rIdFooter\"/><w:pgSz")
        );
        assert!(part("word/_rels/document.xml.rels").contains("Id=\"rIdFooter\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer\" Target=\"footer1.xml\""));
        assert!(part("[Content_Types].xml").contains("<Override PartName=\"/word/footer1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml\"/>"));
    }

    #[test]
    fn headings_paragraphs_and_formatting() {
        let h = document("<h1 align=\"center\">App</h1>");
        assert!(h.contains("<w:pStyle w:val=\"Heading1\"/><w:jc w:val=\"center\"/></w:pPr>"), "{h}");
        assert!(document("<p>Hi</p>").contains("<w:p><w:r><w:t xml:space=\"preserve\">Hi"));
        let c = document("<div align=\"center\">\n\nHi\n\n</div>");
        assert!(c.contains("<w:p><w:pPr><w:jc w:val=\"center\"/></w:pPr><w:r><w:t xml:space=\"preserve\">Hi"), "{c}");
        let d = document(
            "---\ntitle: Q4 <Plan>\nauthor: Me\n---\n# Goals\n\nShip **bold** *it* `x<y` ==now==, {red}red{/}.\n\nSee @sec-g.\n\n## Next {#sec-g}\n",
        );
        assert!(
            d.contains("<w:pStyle w:val=\"Title\"/></w:pPr><w:r><w:t xml:space=\"preserve\">Q4 &lt;Plan&gt;</w:t>"),
            "{d}"
        );
        assert!(d.contains("<w:pStyle w:val=\"Heading1\"/></w:pPr><w:bookmarkStart w:id=\"36\" w:name=\"_h36\"/><w:r><w:t xml:space=\"preserve\">1 </w:t></w:r><w:r><w:t xml:space=\"preserve\">Goals</w:t>"), "{d}");
        assert!(d.contains("<w:r><w:rPr><w:b/><w:bCs/></w:rPr><w:t xml:space=\"preserve\">bold</w:t></w:r>"), "{d}");
        assert!(d.contains("<w:rPr><w:i/><w:iCs/></w:rPr><w:t xml:space=\"preserve\">it</w:t>"), "{d}");
        assert!(
            d.contains("<w:rPr><w:rStyle w:val=\"CodeChar\"/></w:rPr><w:t xml:space=\"preserve\">x&lt;y</w:t>"),
            "{d}"
        );
        assert!(d.contains("<w:highlight w:val=\"yellow\"/></w:rPr><w:t xml:space=\"preserve\">now</w:t>"), "{d}");
        assert!(d.contains("<w:color w:val=\"FF0000\"/></w:rPr><w:t xml:space=\"preserve\">red</w:t>"), "{d}");
        // Quotes curl as in the PDF, in the document's language; code and
        // escaped quotes stay straight.
        let s = document("He said \"it's *fine*\" and `'x'`, \\\"so\\\".");
        let text: String =
            s.split("<w:t xml:space=\"preserve\">").skip(1).map(|t| &t[..t.find('<').unwrap()]).collect();
        assert_eq!(text, "He said “it’s fine” and 'x', &quot;so&quot;.");
        let s = document("---\nlang: de\n---\n\"Ja\"");
        assert!(s.contains("„Ja“"), "{s}");
        let s = document("API\n: Interface.");
        assert!(s.contains("<w:p><w:pPr><w:keepNext/><w:spacing w:after=\"40\"/></w:pPr><w:r><w:rPr><w:b/><w:bCs/></w:rPr><w:t xml:space=\"preserve\">API</w:t></w:r></w:p>"), "{s}");
        assert!(s.contains("<w:p><w:pPr><w:ind w:left=\"720\"/></w:pPr><w:r><w:t xml:space=\"preserve\">Interface.</w:t></w:r></w:p>"), "{s}");
        let n = part_of("Fast^[In *tests*.] code.", "word/footnotes.xml");
        assert!(n.contains("<w:footnote w:id=\"1\">"), "{n}");
        assert!(n.contains("<w:rPr><w:i/><w:iCs/></w:rPr><w:t xml:space=\"preserve\">tests</w:t>"), "{n}");
        let s = document("H~2~O, m^2^");
        assert!(
            s.contains("<w:rPr><w:vertAlign w:val=\"subscript\"/></w:rPr><w:t xml:space=\"preserve\">2</w:t>"),
            "{s}"
        );
        assert!(
            s.contains("<w:rPr><w:vertAlign w:val=\"superscript\"/></w:rPr><w:t xml:space=\"preserve\">2</w:t>"),
            "{s}"
        );
        assert!(d.contains("Section 1.1"), "{d}");
        assert!(d.contains("<w:pgSz w:w=\"11906\" w:h=\"16838\"/>"), "{d}");
    }

    #[test]
    fn lists_are_word_lists() {
        let md = "- one\n- two\n  1. deep\n\n3. three\n\n   more\n- [x] done\n";
        let files = unzip(&to_docx(&parse(md)));
        let part = |name: &str| files.iter().find(|(n, _)| n == name).unwrap().1.clone();
        let d = part("word/document.xml");
        let num =
            |id: usize, lvl: usize| format!("<w:numPr><w:ilvl w:val=\"{lvl}\"/><w:numId w:val=\"{id}\"/></w:numPr>");
        assert!(
            d.contains(&format!(
                "<w:pPr>{}<w:spacing w:after=\"40\"/></w:pPr><w:r><w:t xml:space=\"preserve\">one",
                num(1, 0)
            )),
            "{d}"
        );
        // The last line of a tight list has a paragraph's room below it.
        assert!(d.contains(&format!("{}</w:pPr><w:r><w:t xml:space=\"preserve\">deep", num(2, 1))), "{d}");
        let t = document("- a\n- b\n\nAfter.");
        assert!(t.contains("<w:spacing w:after=\"40\"/></w:pPr><w:r><w:t xml:space=\"preserve\">a"), "{t}");
        assert!(t.contains(&format!("<w:pPr>{}</w:pPr><w:r><w:t xml:space=\"preserve\">b", num(1, 0))), "{t}");
        assert!(d.contains(&format!("<w:pPr>{}</w:pPr><w:r><w:t xml:space=\"preserve\">three", num(3, 0))), "{d}");
        assert!(d.contains("<w:pPr><w:ind w:left=\"720\"/></w:pPr><w:r><w:t xml:space=\"preserve\">more"), "{d}");
        // A task's box hangs where its bullet would be; a numbered one
        // keeps its number.
        assert!(
            d.contains(
                "<w:pPr><w:ind w:left=\"720\" w:hanging=\"360\"/></w:pPr><w:r><w:t xml:space=\"preserve\">☑</w:t>\
                 </w:r><w:r><w:tab/></w:r><w:r><w:t xml:space=\"preserve\">done"
            ),
            "{d}"
        );
        let t = document("1. [ ] call\n");
        assert!(t.contains(&format!("{}</w:pPr><w:r><w:t xml:space=\"preserve\">☐ </w:t>", num(1, 0))), "{t}");
        let quoted = document("- > a\n  >\n  > b\n");
        assert_eq!(quoted.matches("<w:numPr>").count(), 1, "{quoted}");
        let n = part("word/numbering.xml");
        // Each list has its own definition, holding its start, which
        // readers ignoring Word's start overrides (Apple's) still count from.
        let def = |id: usize| {
            let from = n.find(&format!("<w:abstractNum w:abstractNumId=\"{id}\">")).unwrap();
            &n[from..from + n[from..].find("</w:abstractNum>").unwrap()]
        };
        assert!(n.contains("<w:num w:numId=\"3\"><w:abstractNumId w:val=\"2\"/></w:num>"), "{n}");
        assert!(def(2).contains("<w:lvl w:ilvl=\"0\"><w:start w:val=\"3\"/><w:numFmt w:val=\"decimal\"/>"), "{n}");
        assert!(def(1).contains("<w:lvl w:ilvl=\"1\"><w:start w:val=\"1\"/><w:numFmt w:val=\"decimal\"/>"), "{n}");
        assert!(!n.contains("Override"), "{n}");
        assert!(part("[Content_Types].xml").contains("/word/numbering.xml"));
        assert!(part("word/_rels/document.xml.rels").contains("Target=\"numbering.xml\""));
    }

    #[test]
    fn tables_are_word_tables() {
        let md = "| A | B | C |\n|:--|:-:|--:|\n| 1 | < | {bg:yellow}x{/} |\n| 2 | 3 | 4 |\n| ^ | 5 | 6 |\n: Speeds {#tbl-s}\n";
        let d = document(md);
        assert!(d.contains("<w:pStyle w:val=\"Caption\"/><w:keepNext/><w:jc w:val=\"center\"/></w:pPr><w:r><w:rPr><w:b/><w:bCs/></w:rPr><w:t xml:space=\"preserve\">Table 1: </w:t></w:r><w:r><w:t xml:space=\"preserve\">Speeds"), "{d}");
        // Columns as wide as their text, the table centered as in the PDF.
        assert_eq!(d.matches("<w:gridCol w:w=\"579\"/>").count(), 3, "{d}");
        assert!(d.contains("<w:tblW w:w=\"1737\" w:type=\"dxa\"/><w:jc w:val=\"center\"/>"), "{d}");
        // Too wide for the page: the short column keeps its width, the long
        // one has the rest.
        let long = "x ".repeat(200);
        let w = document(&format!("| N | Text |\n|---|---|\n| 1 | {long} |\n"));
        assert!(w.contains("<w:tblW w:w=\"9412\" w:type=\"dxa\"/><w:tblBorders>"), "{w}");
        assert!(w.contains("<w:gridCol w:w=\"579\"/><w:gridCol w:w=\"8833\"/>"), "{w}");
        // In a callout, as wide as the box.
        let w = document(&format!("::: note\n| N | Text |\n|---|---|\n| 1 | {long} |\n:::\n"));
        assert!(w.contains("<w:tblW w:w=\"8952\" w:type=\"dxa\"/>"), "{w}");
        // An HTML table with no <th>: no header row.
        let grid = document("<table><tr><td>a</td></tr><tr><td>b</td></tr></table>");
        assert!(!grid.contains("<w:tblHeader/>") && !grid.contains("<w:b/>"), "{grid}");
        // Its box has room below it.
        assert!(w.contains("<w:tcMar><w:bottom w:w=\"160\" w:type=\"dxa\"/></w:tcMar></w:tcPr>"), "{w}");
        assert!(!document("::: note\nText.\n:::\n").contains("<w:tcMar>"));
        assert!(d.contains("<w:trPr><w:tblHeader/></w:trPr>"), "{d}");
        assert!(
            d.contains(
                "<w:jc w:val=\"right\"/></w:pPr><w:r><w:rPr><w:b/><w:bCs/></w:rPr><w:t xml:space=\"preserve\">C"
            ),
            "{d}"
        );
        // `1 <` spans two columns; `x` fills its cell.
        assert!(d.contains("<w:tcW w:w=\"1158\" w:type=\"dxa\"/><w:gridSpan w:val=\"2\"/></w:tcPr>"), "{d}");
        assert!(d.contains("<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"FFFF00\"/></w:tcPr>"), "{d}");
        // A dark fill, in a cell or inline, has light text.
        let dark = document("| A |\n|---|\n| {bg:navy}n{/} |\n\nA {bg:navy}night{/}.\n");
        assert_eq!(dark.matches("<w:color w:val=\"F6F8FA\"/>").count(), 2, "{dark}");
        // `2` spans down into the `^` below it.
        assert!(d.contains("<w:vMerge w:val=\"restart\"/></w:tcPr><w:p><w:pPr><w:spacing w:after=\"0\"/><w:jc w:val=\"left\"/></w:pPr><w:r><w:t xml:space=\"preserve\">2"), "{d}");
        assert_eq!(d.matches("<w:vMerge/>").count(), 1, "{d}");
        // Every row has a cell per column, counting spans.
        for row in d.split("<w:tr>").skip(1) {
            let spans: usize = row
                .split("<w:tc>")
                .skip(1)
                .map(|c| c.split("<w:gridSpan w:val=\"").nth(1).map_or(1, |v| v[..1].parse().unwrap()))
                .sum();
            assert_eq!(spans, 3, "{row}");
        }
    }

    #[test]
    fn the_abstract_follows_the_byline() {
        let d = document("---\ntitle: T\nabstract: We *find* it.\nlang: es\n---\nBody");
        assert!(
            d.contains(
                "<w:pStyle w:val=\"AbstractHeading\"/></w:pPr><w:r><w:t xml:space=\"preserve\">Resumen</w:t></w:r></w:p>\
                 <w:p><w:pPr><w:pStyle w:val=\"Abstract\"/></w:pPr><w:r><w:t xml:space=\"preserve\">We *find* it.</w:t>"
            ),
            "{d}"
        );
        let styles = part_of("---\nfontsize: 12pt\n---\nx", "word/styles.xml");
        assert!(styles.contains("w:styleId=\"Abstract\""), "{styles}");
        assert!(styles.contains("<w:jc w:val=\"both\"/></w:pPr><w:rPr><w:sz w:val=\"22\"/>"), "{styles}");
    }

    #[test]
    fn the_font_is_the_documents() {
        let styles = |md: &str| part_of(md, "word/styles.xml");
        let set = styles("---\nfont: Georgia & Co\nfontsize: 12.5pt\n---\nx");
        assert!(set.contains("<w:rFonts w:ascii=\"Georgia &amp; Co\" w:hAnsi=\"Georgia &amp; Co\" w:eastAsia=\"Georgia &amp; Co\" w:cs=\"Georgia &amp; Co\"/><w:sz w:val=\"25\"/><w:szCs w:val=\"25\"/>"), "{set}");
        // As the PDF: sizes beyond 6 to 24pt are ignored.
        let plain = styles("---\nfontsize: 40pt\n---\nx");
        assert!(plain.contains("w:ascii=\"Calibri\"") && plain.contains("<w:sz w:val=\"22\"/>"), "{plain}");
    }

    #[test]
    fn emoji_shortcodes_become_emoji() {
        let c = document("A\n\n<!-- secret -->\n\nB <!-- secret --> C\n");
        assert!(!c.contains("secret") && !c.contains("B  C") && !c.contains("> C<"), "{c}");
        let k = document("<kbd>S</kbd>\n");
        assert!(k.contains("<w:bdr w:val=\"single\" w:sz=\"4\" w:space=\"1\" w:color=\"A0A0A0\"/>"), "{k}");
        let u = document("<u>Under</u> <mark>both <ins>x</ins></mark>\n");
        assert!(u.contains("<w:rPr><w:u w:val=\"single\"/></w:rPr><w:t xml:space=\"preserve\">Under</w:t>"), "{u}");
        assert!(u.contains("<w:highlight w:val=\"yellow\"/><w:u w:val=\"single\"/>"), "{u}");
        let d = document("Shipped :tada:\n");
        assert!(d.contains("<w:t xml:space=\"preserve\">🎉</w:t>") && !d.contains(":tada:"), "{d}");
    }

    #[test]
    fn toc_lines_become_tables_of_contents() {
        let d = document("# Intro\n\n[TOC]\n\n## Sub\n");
        let toc = d.find("<w:sdt>").expect(&d);
        assert!(d.find("Heading1").unwrap() < toc && toc < d.find("Heading2").unwrap(), "{d}");
        assert!(!d.contains("[TOC]"), "{d}");
    }

    #[test]
    fn toc_lists_the_headings() {
        let md = "---\ntitle: T\ntoc: true\nlang: de\n---\n# Intro\n\n## Sub *part*\n\n# End\n";
        let d = document(md);
        let at = |h: &str| md.find(h).unwrap();
        // Word's own table of contents, after the title: its entries are
        // filled in, linking to the headings, until Word updates it.
        let toc = d.find("<w:sdt>").expect(&d);
        assert!(d.find("<w:pStyle w:val=\"Title\"/>").unwrap() < toc && toc < d.find("Heading1").unwrap(), "{d}");
        assert!(
            d.contains(
                "<w:pStyle w:val=\"TOCHeading\"/></w:pPr><w:r><w:t xml:space=\"preserve\">Inhaltsverzeichnis</w:t>"
            ),
            "{d}"
        );
        assert!(d.contains("<w:instrText xml:space=\"preserve\"> TOC \\o \"1-6\" \\h \\z \\u </w:instrText>"), "{d}");
        assert!(
            d.contains(&format!(
                "<w:pStyle w:val=\"TOC2\"/></w:pPr><w:hyperlink w:anchor=\"_h{}\" w:history=\"1\"><w:r><w:t xml:space=\"preserve\">1.1 Sub part</w:t>",
                at("## Sub")
            )),
            "{d}"
        );
        assert_eq!(d.matches("w:fldCharType=\"end\"").count(), 1, "{d}");
        assert!(d.contains(&format!("_h{}\" w:history=\"1\"><w:r><w:t xml:space=\"preserve\">2 End</w:t></w:r></w:hyperlink><w:r><w:fldChar w:fldCharType=\"end\"/>", at("# End"))), "{d}");
        assert!(!document("# A\n").contains("<w:sdt>"));
        assert!(part_of(md, "word/styles.xml").contains("w:styleId=\"TOC6\""));
    }

    #[test]
    fn links_go_to_pages_and_headings() {
        let files = unzip(&to_docx(&parse(
            "See [the site](https://x.org/a?b=1&c=2), [plan](#plan) and [gone](#gone).\n\n# Plan\n",
        )));
        let part = |name: &str| files.iter().find(|(n, _)| n == name).unwrap().1.clone();
        let d = part("word/document.xml");
        assert!(d.contains("<w:hyperlink r:id=\"rIdL1\"><w:r><w:rPr><w:rStyle w:val=\"Hyperlink\"/></w:rPr><w:t xml:space=\"preserve\">the site</w:t></w:r></w:hyperlink>"), "{d}");
        let at = "See [the site](https://x.org/a?b=1&c=2), [plan](#plan) and [gone](#gone).\n\n".len();
        assert!(d.contains(&format!("<w:hyperlink w:anchor=\"_h{at}\">")), "{d}");
        assert!(d.contains(&format!("<w:bookmarkStart w:id=\"{at}\" w:name=\"_h{at}\"/>")), "{d}");
        assert!(d.contains("<w:t xml:space=\"preserve\">gone</w:t>") && d.matches("<w:hyperlink").count() == 2, "{d}");
        // A title is the link's ScreenTip.
        let titled = unzip(&to_docx(&parse("[a](https://x.org \"A & B\")")));
        let d = &titled.iter().find(|(n, _)| n == "word/document.xml").unwrap().1;
        assert!(d.contains("<w:hyperlink r:id=\"rIdL1\" w:tooltip=\"A &amp; B\">"), "{d}");
        let rels = part("word/_rels/document.xml.rels");
        assert!(rels.contains("Id=\"rIdL1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink\" Target=\"https://x.org/a?b=1&amp;c=2\" TargetMode=\"External\""), "{rels}");
    }

    #[test]
    fn footnotes_are_word_footnotes() {
        let md = "Claim[^a] and again[^a], then[^b] and[^none].\n\n[^a]: Source, [site](https://x.org).\n\n> [^b]: In a quote.\n";
        let files = unzip(&to_docx(&parse(md)));
        let part = |name: &str| files.iter().find(|(n, _)| n == name).unwrap().1.clone();
        let d = part("word/document.xml");
        for id in 1..=3 {
            assert!(
                d.contains(&format!(
                    "<w:rStyle w:val=\"FootnoteReference\"/></w:rPr><w:footnoteReference w:id=\"{id}\"/>"
                )),
                "{d}"
            );
        }
        assert!(!d.contains("w:id=\"4\"") && !d.contains("Source"), "{d}");
        let f = part("word/footnotes.xml");
        assert!(f.contains("<w:footnote w:id=\"1\"><w:p><w:pPr><w:pStyle w:val=\"FootnoteText\"/></w:pPr><w:r><w:rPr><w:rStyle w:val=\"FootnoteReference\"/></w:rPr><w:footnoteRef/></w:r><w:r><w:t xml:space=\"preserve\"> </w:t></w:r><w:r><w:t xml:space=\"preserve\">Source, </w:t>"), "{f}");
        assert!(f.contains("<w:footnote w:id=\"3\"><w:p><w:pPr><w:pStyle w:val=\"FootnoteText\"/>"), "{f}");
        assert!(f.contains("In a quote."), "{f}");
        assert!(f.contains("<w:hyperlink r:id=\"rIdL1\">") && f.contains("<w:hyperlink r:id=\"rIdL2\">"), "{f}");
        assert!(part("word/_rels/footnotes.xml.rels").contains("Id=\"rIdL2\""));
        assert!(part("word/_rels/document.xml.rels").contains("Target=\"footnotes.xml\""));
        assert!(part("[Content_Types].xml").contains("/word/footnotes.xml"));
        let cyclic = unzip(&to_docx(&parse("A[^a].\n\n[^a]: See[^b].\n\n[^b]: And[^a].\n")));
        let f = &cyclic.iter().find(|(n, _)| n == "word/footnotes.xml").unwrap().1;
        assert_eq!(f.matches("<w:footnoteRef/>").count(), 1, "{f}");
        assert!(!f.contains("footnoteReference"), "{f}");
    }

    #[test]
    fn environments_and_callouts_are_named() {
        let d = document(
            "::: theorem Convergence {#thm-c}\nIt *converges*.\n:::\n\n::: tip Speed\nCache it.\n:::\n\n::: proof\nClear.\n:::\n",
        );
        assert!(d.contains("<w:p><w:pPr><w:keepNext/></w:pPr><w:r><w:rPr><w:b/><w:bCs/></w:rPr><w:t xml:space=\"preserve\">Theorem 1</w:t></w:r><w:r><w:t xml:space=\"preserve\"> (</w:t></w:r><w:r><w:t xml:space=\"preserve\">Convergence</w:t></w:r><w:r><w:t xml:space=\"preserve\">)</w:t>"), "{d}");
        // A callout is a one-cell table, ruled in its color and tinted.
        let tip = "<w:tblBorders><w:left w:val=\"single\" w:sz=\"24\" w:space=\"0\" w:color=\"059669\"/></w:tblBorders><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"EEF8F5\"/>";
        assert!(d.contains(tip), "{d}");
        assert!(d.contains("<w:p><w:pPr><w:keepNext/></w:pPr><w:r><w:rPr><w:b/><w:bCs/></w:rPr><w:t xml:space=\"preserve\">Tip</w:t></w:r><w:r><w:t xml:space=\"preserve\">: </w:t></w:r><w:r><w:t xml:space=\"preserve\">Speed"), "{d}");
        assert!(
            d.contains("<w:p><w:r><w:t xml:space=\"preserve\">Cache it.</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"),
            "{d}"
        );
        // A list in one keeps its own indent inside the cell; a table last
        // in one is followed by the paragraph a cell ends with.
        let listed = document("::: note\n- a\n  - b\n\n| x |\n|---|\n| 1 |\n:::");
        assert!(listed.contains("<w:numPr><w:ilvl w:val=\"1\"/>"), "{listed}");
        assert!(
            listed.contains("</w:tbl><w:p><w:pPr><w:spacing w:after=\"0\"/></w:pPr></w:p></w:tc></w:tr></w:tbl>"),
            "{listed}"
        );
        assert!(d.contains("<w:t xml:space=\"preserve\">Proof</w:t></w:r></w:p>"), "{d}");
        // A `<details>` is headed by its summary alone.
        let folded = document("<details>\n<summary>More</summary>\n\nText.\n</details>");
        assert!(
            folded.contains("<w:t xml:space=\"preserve\">More</w:t></w:r></w:p>") && !folded.contains(">Details<"),
            "{folded}"
        );
        // Callouts one after another stay two boxes: a short line below each.
        let two = document("::: note\nA.\n:::\n\n::: note\nB.\n:::\n\nText.");
        assert_eq!(
            two.matches("</w:tbl><w:p><w:pPr><w:spacing w:before=\"0\" w:after=\"0\" w:line=\"120\"").count(),
            2,
            "{two}"
        );
    }

    struct Fake;
    impl DocxResources for Fake {
        fn equation(&self, math: &str, display: bool) -> Option<String> {
            (math != "bad").then(|| format!("<m:oMath>{math}{display}</m:oMath>"))
        }
        fn image(&self, url: &str) -> Option<DocxImage> {
            let wide = if url == "big.png" { 2000 } else { 200 };
            (url != "missing.png").then(|| DocxImage {
                bytes: b"PNGDATA".to_vec(),
                format: "png",
                width: wide,
                height: wide / 2,
            })
        }
    }

    #[test]
    fn images_are_embedded() {
        let md = "![Speed by tool](a.png){width=50% #fig-s}\n\nIcon ![x](a.png){width=2cm} and ![gone](missing.png).\n\n![](big.png)\n";
        let files = unzip(&to_docx_with(&parse(md), &Fake));
        let part = |name: &str| files.iter().find(|(n, _)| n == name).map(|(_, d)| d.clone());
        let d = part("word/document.xml").unwrap();
        // Stored once per file, related from the document and its footnotes.
        assert_eq!(part("word/media/image1.png").as_deref(), Some("PNGDATA"));
        assert_eq!(part("word/media/image2.png").as_deref(), Some("PNGDATA"));
        assert!(part("word/media/image3.png").is_none());
        let rels = part("word/_rels/document.xml.rels").unwrap();
        assert!(rels.contains("Id=\"rIdI1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"media/image1.png\""), "{rels}");
        assert!(part("word/_rels/footnotes.xml.rels").unwrap().contains("rIdI2"));
        assert!(
            part("[Content_Types].xml").unwrap().contains("<Default Extension=\"png\" ContentType=\"image/png\"/>")
        );
        // A title is kept with the alt text.
        let titled = unzip(&to_docx_with(&parse("![Speed](a.png \"Fast & slow\")"), &Fake));
        let t = &titled.iter().find(|(n, _)| n == "word/document.xml").unwrap().1;
        assert!(t.contains("descr=\"Speed\" title=\"Fast &amp; slow\"/>"), "{t}");
        // Half the text width, keeping its shape; then its numbered caption.
        let half = 9412 * 635 / 2;
        assert!(d.contains(&format!("<w:p><w:pPr><w:keepNext/><w:jc w:val=\"center\"/></w:pPr><w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\"><wp:extent cx=\"{half}\" cy=\"{}\"/><wp:docPr id=\"1\" name=\"Picture 1\" descr=\"Speed by tool\"/>", half / 2)), "{d}");
        assert!(d.contains("<a:blip r:embed=\"rIdI1\"/>"), "{d}");
        assert!(d.contains("<w:pStyle w:val=\"Caption\"/><w:jc w:val=\"center\"/></w:pPr><w:r><w:rPr><w:b/><w:bCs/></w:rPr><w:t xml:space=\"preserve\">Figure 1: </w:t></w:r><w:r><w:t xml:space=\"preserve\">Speed by tool"), "{d}");
        // Inline, 2 cm wide; the same file again; a missing one as its text.
        assert!(d.contains("<wp:extent cx=\"720000\" cy=\"360000\"/><wp:docPr id=\"2\""), "{d}");
        assert!(d.contains("<w:t xml:space=\"preserve\">gone</w:t>"), "{d}");
        // A large picture shrinks to the text width.
        assert!(d.contains(&format!("<wp:extent cx=\"{}\" cy=\"{half}\"/><wp:docPr id=\"3\"", 2 * half)), "{d}");
        assert!(d.contains("xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\""));
        assert_eq!(length_emu("3in", 0), Some(3 * 914_400));
        assert_eq!(length_emu("96", 0), Some(914_400));
        assert_eq!(length_emu("-2cm", 0), None);
        assert_eq!(length_emu("wide", 0), None);
    }

    #[test]
    fn formulas_become_equations() {
        let files = unzip(&to_docx_with(&parse("Let $x$ and $bad$.\n\n$$ y $$\n\n$$ z $$ {#eq-z}\n"), &Fake));
        let d = &files.iter().find(|(n, _)| n == "word/document.xml").unwrap().1;
        assert!(d.contains("xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\""), "{d}");
        assert!(d.contains("<w:t xml:space=\"preserve\">Let </w:t></w:r><m:oMath>xfalse</m:oMath><w:r>"), "{d}");
        assert!(d.contains("<w:rStyle w:val=\"MathChar\"/></w:rPr><w:t xml:space=\"preserve\">bad</w:t>"), "{d}");
        assert!(d.contains("<w:p><m:oMathPara><m:oMath>ytrue</m:oMath></m:oMathPara></w:p>"), "{d}");
        assert!(d.contains("<w:tab w:val=\"center\" w:pos=\"4706\"/><w:tab w:val=\"right\" w:pos=\"9412\"/></w:tabs></w:pPr><w:r><w:tab/></w:r><m:oMath>ztrue</m:oMath><w:r><w:tab/></w:r><w:r><w:t xml:space=\"preserve\">(1)</w:t>"), "{d}");
    }

    #[test]
    fn code_quotes_and_breaks() {
        let d = document("> Quoted\n\n```\nfn a() {}\n  b\n```\n\n---\n");
        assert!(d.contains("<w:pStyle w:val=\"Quote\"/></w:pPr><w:r><w:t xml:space=\"preserve\">Quoted</w:t>"), "{d}");
        assert!(d.contains("<w:pStyle w:val=\"Code\"/></w:pPr><w:r><w:t xml:space=\"preserve\">  b</w:t>"), "{d}");
        assert!(d.contains("<w:pBdr><w:bottom"), "{d}");
    }

    #[test]
    fn page_breaks() {
        let d = document("Cover\n\n\\pagebreak\n\nNext");
        assert!(d.contains("Cover</w:t></w:r></w:p><w:p><w:r><w:br w:type=\"page\"/></w:r></w:p><w:p>"), "{d}");
    }
}
