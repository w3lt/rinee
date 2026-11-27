//! Word (.docx) export: the document as WordprocessingML in a zip package,
//! for readers who want a file they can edit in Word.
//!
//! Element order inside `w:pPr` and `w:rPr` follows the schema: Word
//! rejects files that get it wrong.

use std::fmt::Write;

use crate::ast::{Block, BlockKind, Document, Inline, InlineKind};
use crate::refs::{Numbering, numbering};

/// The document as a .docx file.
pub fn to_docx(doc: &Document) -> Vec<u8> {
    let mut w = Writer { numbering: numbering(doc), body: String::new() };
    w.title_block(doc);
    w.blocks(&doc.blocks, Context::default());
    let fm = doc.front_matter.as_ref();
    let get = |k: &str| fm.and_then(|f| f.get(k)).unwrap_or_default();
    let letter = matches!(get("paper").to_ascii_lowercase().as_str(), "us-letter" | "letter");
    let (width, height) = if letter { (12240, 15840) } else { (11906, 16838) };
    let lang = fm.and_then(|f| f.get("lang")).unwrap_or("en");
    let document = format!(
        "{XML}<w:document xmlns:w=\"{W}\" xmlns:r=\"{R}\"><w:body>{}<w:sectPr><w:pgSz w:w=\"{width}\" \
         w:h=\"{height}\"/><w:pgMar w:top=\"1361\" w:right=\"1247\" w:bottom=\"1361\" w:left=\"1247\" \
         w:header=\"708\" w:footer=\"708\" w:gutter=\"0\"/></w:sectPr></w:body></w:document>",
        w.body
    );
    let core = format!(
        "{XML}<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:title>{}</dc:title><dc:creator>{}</dc:creator>\
         </cp:coreProperties>",
        escape(get("title")),
        escape(get("author"))
    );
    zip(&[
        ("[Content_Types].xml", CONTENT_TYPES.as_bytes()),
        ("_rels/.rels", RELS.as_bytes()),
        ("docProps/core.xml", core.as_bytes()),
        ("word/_rels/document.xml.rels", DOCUMENT_RELS.as_bytes()),
        ("word/styles.xml", styles(lang).as_bytes()),
        ("word/document.xml", document.as_bytes()),
    ])
}

const XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

const CONTENT_TYPES: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
<Default Extension=\"xml\" ContentType=\"application/xml\"/>\
<Override PartName=\"/word/document.xml\" \
ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>\
<Override PartName=\"/word/styles.xml\" \
ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/>\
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

const DOCUMENT_RELS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rIdStyles\" \
Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>\
</Relationships>";

/// Paragraph and character styles, named as Word names its own so its
/// navigation pane and table of contents pick the headings up.
fn styles(lang: &str) -> String {
    let mut s = format!(
        "{XML}<w:styles xmlns:w=\"{W}\"><w:docDefaults><w:rPrDefault><w:rPr>\
         <w:rFonts w:ascii=\"Calibri\" w:hAnsi=\"Calibri\" w:eastAsia=\"Calibri\" w:cs=\"Calibri\"/>\
         <w:sz w:val=\"22\"/><w:szCs w:val=\"22\"/><w:lang w:val=\"{}\"/></w:rPr></w:rPrDefault>\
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
        "Quote",
        "Quote",
        "<w:pBdr><w:left w:val=\"single\" w:sz=\"18\" w:space=\"8\" w:color=\"D0D7DE\"/></w:pBdr>\
         <w:ind w:left=\"360\"/>",
        "<w:i/><w:iCs/><w:color w:val=\"404040\"/>",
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
    shade: Option<String>,
}

struct Writer {
    numbering: Numbering,
    body: String,
}

impl Writer {
    fn title_block(&mut self, doc: &Document) {
        let Some(fm) = &doc.front_matter else { return };
        if let Some(t) = fm.get("title") {
            self.text_paragraph("Title", t);
        }
        let byline: Vec<&str> = ["subtitle", "author", "date"].iter().filter_map(|k| fm.get(k)).collect();
        if !byline.is_empty() {
            self.text_paragraph("Subtitle", &byline.join(" · "));
        }
    }

    fn text_paragraph(&mut self, style: &str, text: &str) {
        let _ = write!(self.body, "<w:p><w:pPr><w:pStyle w:val=\"{style}\"/></w:pPr>");
        run(&mut self.body, text, &Fmt::default());
        self.body.push_str("</w:p>");
    }

    fn blocks(&mut self, blocks: &[Block], cx: Context) {
        for b in blocks {
            self.block(b, cx);
        }
    }

    fn block(&mut self, b: &Block, cx: Context) {
        let style = if cx.quote { Some("Quote") } else { None };
        match &b.kind {
            BlockKind::Paragraph(inl) => self.paragraph(style, inl),
            BlockKind::Heading { level, content, .. } => {
                let style = format!("Heading{}", level.clamp(&1, &6));
                let _ = write!(self.body, "<w:p><w:pPr><w:pStyle w:val=\"{style}\"/></w:pPr>");
                if let Some(n) = self.numbering.blocks.get(&b.span.start) {
                    run(&mut self.body, &format!("{n} "), &Fmt::default());
                }
                self.inlines(content, &Fmt::default());
                self.body.push_str("</w:p>");
            }
            BlockKind::CodeBlock { code, .. } => {
                for line in code.trim_end_matches('\n').split('\n') {
                    self.text_paragraph("Code", line);
                }
                // Space after the block, as other paragraphs have.
                self.body.push_str("<w:p><w:pPr><w:pStyle w:val=\"Code\"/><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"auto\"/></w:pPr></w:p>");
            }
            BlockKind::MathBlock { math, .. } => {
                self.body.push_str("<w:p><w:pPr><w:jc w:val=\"center\"/></w:pPr>");
                run(&mut self.body, math, &Fmt { style: Some("MathChar"), ..Fmt::default() });
                if let Some(n) = self.numbering.blocks.get(&b.span.start) {
                    run(&mut self.body, &format!("    {n}"), &Fmt::default());
                }
                self.body.push_str("</w:p>");
            }
            BlockKind::Quote(inner) => self.blocks(inner, Context { quote: true }),
            BlockKind::Container { title, blocks, .. } => {
                if !title.is_empty() {
                    let bold = Fmt { bold: true, ..Fmt::default() };
                    self.body.push_str("<w:p>");
                    self.inlines(title, &bold);
                    self.body.push_str("</w:p>");
                }
                self.blocks(blocks, cx);
            }
            // Until they have Word forms of their own: their text.
            BlockKind::List(l) => {
                for (i, item) in l.items.iter().enumerate() {
                    let marker = if l.ordered { format!("{}. ", l.start + i as u64) } else { "• ".to_owned() };
                    for (j, b) in item.blocks.iter().enumerate() {
                        if let (0, BlockKind::Paragraph(inl)) = (j, &b.kind) {
                            self.body.push_str("<w:p>");
                            run(&mut self.body, &marker, &Fmt::default());
                            self.inlines(inl, &Fmt::default());
                            self.body.push_str("</w:p>");
                        } else {
                            self.block(b, cx);
                        }
                    }
                }
            }
            BlockKind::Table(t) => {
                for row in std::iter::once(&t.header).chain(&t.rows) {
                    self.body.push_str("<w:p>");
                    for (i, cell) in row.iter().enumerate() {
                        if i > 0 {
                            self.body.push_str("<w:r><w:tab/></w:r>");
                        }
                        self.inlines(&cell.content, &Fmt::default());
                    }
                    self.body.push_str("</w:p>");
                }
            }
            BlockKind::Figure { image, .. } => {
                if let InlineKind::Image { alt, .. } = &image.kind {
                    self.text_paragraph("Normal", alt);
                }
            }
            BlockKind::ThematicBreak => self.body.push_str(
                "<w:p><w:pPr><w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"1\" \
                 w:color=\"D0D7DE\"/></w:pBdr></w:pPr></w:p>",
            ),
            BlockKind::FootnoteDef { .. } => {}
        }
    }

    fn paragraph(&mut self, style: Option<&str>, inl: &[Inline]) {
        self.body.push_str("<w:p>");
        if let Some(s) = style {
            let _ = write!(self.body, "<w:pPr><w:pStyle w:val=\"{s}\"/></w:pPr>");
        }
        self.inlines(inl, &Fmt::default());
        self.body.push_str("</w:p>");
    }

    fn inlines(&mut self, inl: &[Inline], fmt: &Fmt) {
        for i in inl {
            self.inline(i, fmt);
        }
    }

    fn inline(&mut self, i: &Inline, fmt: &Fmt) {
        let with = |f: &dyn Fn(&mut Fmt)| {
            let mut f2 = fmt.clone();
            f(&mut f2);
            f2
        };
        match &i.kind {
            InlineKind::Text(t) => run(&mut self.body, t, fmt),
            InlineKind::Escape(c) => run(&mut self.body, &c.to_string(), fmt),
            InlineKind::SoftBreak => run(&mut self.body, " ", fmt),
            InlineKind::HardBreak => self.body.push_str("<w:r><w:br/></w:r>"),
            InlineKind::Code { code, .. } => run(&mut self.body, code, &with(&|f| f.style = Some("CodeChar"))),
            InlineKind::Math { math, .. } => run(&mut self.body, math, &with(&|f| f.style = Some("MathChar"))),
            InlineKind::Emph(c) => self.inlines(c, &with(&|f| f.italic = true)),
            InlineKind::Strong(c) => self.inlines(c, &with(&|f| f.bold = true)),
            InlineKind::Strike(c) => self.inlines(c, &with(&|f| f.strike = true)),
            InlineKind::Highlight(c) => self.inlines(c, &with(&|f| f.highlight = true)),
            InlineKind::Color { color, background, children } => {
                let hex = color.to_hex().trim_start_matches('#').to_ascii_uppercase();
                let f = if *background {
                    with(&|f| f.shade = Some(hex.clone()))
                } else {
                    with(&|f| f.color = Some(hex.clone()))
                };
                self.inlines(children, &f);
            }
            InlineKind::Link { children, .. } => self.inlines(children, fmt),
            InlineKind::Image { alt, .. } => run(&mut self.body, alt, fmt),
            InlineKind::Ref(label) => {
                let text = self.numbering.targets.get(label).map_or_else(|| format!("@{label}"), |t| t.text.clone());
                run(&mut self.body, &text, fmt);
            }
            InlineKind::FootnoteRef(_) => {}
        }
    }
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
    if let Some(c) = &fmt.shade {
        let _ = write!(props, "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{c}\"/>");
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
            out.push((name, String::from_utf8(data.to_vec()).unwrap()));
            i += 30 + name_len + size;
        }
        assert!(z[i..].starts_with(&0x0201_4b50u32.to_le_bytes()));
        out
    }

    fn document(md: &str) -> String {
        let files = unzip(&to_docx(&parse(md)));
        files.into_iter().find(|(n, _)| n == "word/document.xml").unwrap().1
    }

    #[test]
    fn crc_matches_the_standard() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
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
                "word/styles.xml",
                "word/document.xml"
            ]
        );
    }

    #[test]
    fn headings_paragraphs_and_formatting() {
        let d = document(
            "---\ntitle: Q4 <Plan>\nauthor: Me\n---\n# Goals\n\nShip **bold** *it* `x<y` ==now==, {red}red{/}.\n\nSee @sec-g.\n\n## Next {#sec-g}\n",
        );
        assert!(
            d.contains("<w:pStyle w:val=\"Title\"/></w:pPr><w:r><w:t xml:space=\"preserve\">Q4 &lt;Plan&gt;</w:t>"),
            "{d}"
        );
        assert!(d.contains("<w:pStyle w:val=\"Heading1\"/></w:pPr><w:r><w:t xml:space=\"preserve\">1 </w:t></w:r><w:r><w:t xml:space=\"preserve\">Goals</w:t>"), "{d}");
        assert!(d.contains("<w:r><w:rPr><w:b/><w:bCs/></w:rPr><w:t xml:space=\"preserve\">bold</w:t></w:r>"), "{d}");
        assert!(d.contains("<w:rPr><w:i/><w:iCs/></w:rPr><w:t xml:space=\"preserve\">it</w:t>"), "{d}");
        assert!(
            d.contains("<w:rPr><w:rStyle w:val=\"CodeChar\"/></w:rPr><w:t xml:space=\"preserve\">x&lt;y</w:t>"),
            "{d}"
        );
        assert!(d.contains("<w:highlight w:val=\"yellow\"/></w:rPr><w:t xml:space=\"preserve\">now</w:t>"), "{d}");
        assert!(d.contains("<w:color w:val=\"FF0000\"/></w:rPr><w:t xml:space=\"preserve\">red</w:t>"), "{d}");
        assert!(d.contains("Section 1.1"), "{d}");
        assert!(d.contains("<w:pgSz w:w=\"11906\" w:h=\"16838\"/>"), "{d}");
    }

    #[test]
    fn code_quotes_and_breaks() {
        let d = document("> Quoted\n\n```\nfn a() {}\n  b\n```\n\n---\n");
        assert!(d.contains("<w:pStyle w:val=\"Quote\"/></w:pPr><w:r><w:t xml:space=\"preserve\">Quoted</w:t>"), "{d}");
        assert!(d.contains("<w:pStyle w:val=\"Code\"/></w:pPr><w:r><w:t xml:space=\"preserve\">  b</w:t>"), "{d}");
        assert!(d.contains("<w:pBdr><w:bottom"), "{d}");
    }
}
