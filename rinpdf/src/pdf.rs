//! Writes laid-out pages as a PDF file.

use std::fmt::Write as _;

use crate::font::{self, Font};

/// A page: its content stream and the links on it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    /// PDF content operators. Text in it is written as hex strings, so it
    /// stays ASCII.
    pub content: String,
    pub links: Vec<Link>,
}

/// A rectangle on a page that opens `url`.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    /// Left, bottom, right, top, in points.
    pub rect: [f32; 4],
    pub url: String,
}

/// The document's metadata, for the reader's window title and properties.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    pub title: Option<String>,
    pub author: Option<String>,
}

/// A TrueType font embedded in the PDF, its glyphs numbered from 0: the
/// numbers page content shows them by.
#[derive(Clone, Debug, PartialEq)]
pub struct FontFile {
    /// The name a page's content selects it by.
    pub resource: &'static str,
    /// Its PostScript name, after the tag that names its subset.
    pub name: String,
    pub descriptor: Descriptor,
    /// Each glyph's width, in thousandths of the font size.
    pub widths: Vec<f32>,
    /// The text glyphs show, for copying and searching.
    pub text: Vec<(u16, String)>,
    /// The font file.
    pub data: Vec<u8>,
}

/// A font's measures and kind; lengths in thousandths of the font size.
#[derive(Clone, Debug, PartialEq)]
pub struct Descriptor {
    /// The PDF's font flags: fixed-pitch, serif, italic and so on.
    pub flags: u32,
    /// Left, bottom, right, top of all its glyphs together.
    pub bbox: [f32; 4],
    /// Degrees counterclockwise from upright.
    pub italic_angle: f32,
    pub ascent: f32,
    pub descent: f32,
    pub cap_height: f32,
}

const CATALOG: usize = 1;
const PAGES: usize = 2;
const INFO: usize = 3;
/// The standard fonts are the objects from here on, in `Font::ALL`'s order.
const FIRST_FONT: usize = 4;
/// The embedded fonts follow them, `FONT_OBJECTS` each.
const FIRST_EMBEDDED: usize = FIRST_FONT + Font::ALL.len();
/// A font's objects: the font, its CID font, descriptor, file and text map.
const FONT_OBJECTS: usize = 5;

/// The PDF of `pages`, each `size` (width, height) points, showing the
/// standard fonts and the glyphs of `fonts`.
pub fn write(pages: &[Page], fonts: &[FontFile], size: (f32, f32), info: &Info) -> Vec<u8> {
    // Each page takes an object for itself, one for its content, and one
    // for each link.
    let mut first = FIRST_EMBEDDED + FONT_OBJECTS * fonts.len();
    let mut ids = Vec::with_capacity(pages.len());
    for p in pages {
        ids.push(first);
        first += 2 + p.links.len();
    }
    let mut w = Writer { out: b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n".to_vec(), offsets: vec![0; first] };

    w.object(CATALOG, &format!("<< /Type /Catalog /Pages {PAGES} 0 R >>"));
    let kids: Vec<String> = ids.iter().map(|id| format!("{id} 0 R")).collect();
    w.object(PAGES, &format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), pages.len()));
    let mut meta = String::from("<< /Producer (rinpdf)");
    for (key, value) in [("Title", &info.title), ("Author", &info.author)] {
        if let Some(v) = value {
            let _ = write!(meta, " /{key} {}", text_string(v));
        }
    }
    meta.push_str(" >>");
    w.object(INFO, &meta);
    let mut resources = String::new();
    for (i, f) in Font::ALL.iter().enumerate() {
        let body = format!("<< /Type /Font /Subtype /Type1 /BaseFont /{} /Encoding /WinAnsiEncoding >>", f.base_name());
        w.object(FIRST_FONT + i, &body);
        let _ = write!(resources, " /{} {} 0 R", f.resource(), FIRST_FONT + i);
    }
    for (i, font) in fonts.iter().enumerate() {
        let id = FIRST_EMBEDDED + FONT_OBJECTS * i;
        w.font(id, font);
        let _ = write!(resources, " /{} {id} 0 R", font.resource);
    }

    let (width, height) = size;
    for (page, &id) in pages.iter().zip(&ids) {
        let links: Vec<usize> = (id + 2..id + 2 + page.links.len()).collect();
        let annots: Vec<String> = links.iter().map(|l| format!("{l} 0 R")).collect();
        let body = format!(
            "<< /Type /Page /Parent {PAGES} 0 R /MediaBox [0 0 {} {}] /Resources << /Font <<{resources} >> >> \
             /Contents {} 0 R /Annots [{}] >>",
            num(width),
            num(height),
            id + 1,
            annots.join(" ")
        );
        w.object(id, &body);
        w.object(id + 1, &format!("<< /Length {} >>\nstream\n{}\nendstream", page.content.len(), page.content));
        for (link, &lid) in page.links.iter().zip(&links) {
            let [x0, y0, x1, y1] = link.rect.map(num);
            let body = format!(
                "<< /Type /Annot /Subtype /Link /Rect [{x0} {y0} {x1} {y1}] /Border [0 0 0] \
                 /A << /S /URI /URI {} >> >>",
                hex(link.url.as_bytes())
            );
            w.object(lid, &body);
        }
    }
    w.finish()
}

struct Writer {
    out: Vec<u8>,
    /// Where each object starts, by number; object 0 is the free list.
    offsets: Vec<usize>,
}

impl Writer {
    fn object(&mut self, id: usize, body: &str) {
        self.offsets[id] = self.out.len();
        self.out.extend_from_slice(format!("{id} 0 obj\n{body}\nendobj\n").as_bytes());
    }

    /// A stream object: `dict`'s entries, its length added, then `data`.
    fn stream(&mut self, id: usize, dict: &str, data: &[u8]) {
        self.offsets[id] = self.out.len();
        let head = format!("{id} 0 obj\n<< /Length {}{dict} >>\nstream\n", data.len());
        self.out.extend_from_slice(head.as_bytes());
        self.out.extend_from_slice(data);
        self.out.extend_from_slice(b"\nendstream\nendobj\n");
    }

    /// `font` as the objects from `id` on: a Type 0 font showing glyphs by
    /// their two-byte numbers, its TrueType CID font, descriptor, file and
    /// the map from glyphs to text.
    fn font(&mut self, id: usize, font: &FontFile) {
        let (cid, descriptor, file, text) = (id + 1, id + 2, id + 3, id + 4);
        let name = &font.name;
        self.object(
            id,
            &format!(
                "<< /Type /Font /Subtype /Type0 /BaseFont /{name} /Encoding /Identity-H \
                 /DescendantFonts [{cid} 0 R] /ToUnicode {text} 0 R >>"
            ),
        );
        let widths: Vec<String> = font.widths.iter().map(|&w| num(w)).collect();
        self.object(
            cid,
            &format!(
                "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /{name} \
                 /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> \
                 /FontDescriptor {descriptor} 0 R /W [0 [{}]] /CIDToGIDMap /Identity >>",
                widths.join(" ")
            ),
        );
        let d = &font.descriptor;
        let [x0, y0, x1, y1] = d.bbox.map(num);
        self.object(
            descriptor,
            &format!(
                "<< /Type /FontDescriptor /FontName /{name} /Flags {} /FontBBox [{x0} {y0} {x1} {y1}] \
                 /ItalicAngle {} /Ascent {} /Descent {} /CapHeight {} /StemV 80 /FontFile2 {file} 0 R >>",
                d.flags,
                num(d.italic_angle),
                num(d.ascent),
                num(d.descent),
                num(d.cap_height)
            ),
        );
        self.stream(file, &format!(" /Length1 {}", font.data.len()), &font.data);
        let cmap = to_unicode(&font.text);
        self.stream(text, "", cmap.as_bytes());
    }

    fn finish(mut self) -> Vec<u8> {
        let xref = self.out.len();
        let mut table = format!("xref\n0 {}\n0000000000 65535 f \n", self.offsets.len());
        for offset in &self.offsets[1..] {
            let _ = writeln!(table, "{offset:010} 00000 n ");
        }
        let _ = write!(
            table,
            "trailer\n<< /Size {} /Root {CATALOG} 0 R /Info {INFO} 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            self.offsets.len()
        );
        self.out.extend_from_slice(table.as_bytes());
        self.out
    }
}

/// `v` as a PDF number: at most two decimals, no trailing zeros.
pub fn num(v: f32) -> String {
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".to_owned() } else { s.to_owned() }
}

/// `bytes` as a PDF hex string.
pub fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2 + 2);
    s.push('<');
    for b in bytes {
        let _ = write!(s, "{b:02X}");
    }
    s.push('>');
    s
}

/// `text` in a standard font's encoding, as a hex string to show.
pub fn shown(text: &str) -> String {
    hex(&text.chars().map(font::encode).collect::<Vec<_>>())
}

/// The CMap that tells a reader the text each glyph shows.
fn to_unicode(text: &[(u16, String)]) -> String {
    let mut cmap = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
         1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    // A CMap section holds at most 100 entries.
    for chunk in text.chunks(100) {
        let _ = writeln!(cmap, "{} beginbfchar", chunk.len());
        for (code, text) in chunk {
            let utf16: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
            let _ = writeln!(cmap, "{} {}", hex(&code.to_be_bytes()), hex(&utf16));
        }
        cmap.push_str("endbfchar\n");
    }
    cmap.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    cmap
}

/// `text` as a PDF text string (UTF-16BE), for metadata.
fn text_string(text: &str) -> String {
    let mut bytes = vec![0xfe, 0xff];
    bytes.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
    hex(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_numbers_short() {
        assert_eq!(num(12.0), "12");
        assert_eq!(num(0.5), "0.5");
        assert_eq!(num(595.276), "595.28");
        assert_eq!(num(-0.001), "0");
    }

    #[test]
    fn shows_text_as_win_ansi_hex() {
        assert_eq!(shown("Hé"), "<48E9>");
        assert_eq!(text_string("A"), "<FEFF0041>");
    }

    #[test]
    fn maps_glyphs_to_their_text() {
        let cmap = to_unicode(&[(1, "a".into()), (2, "fi".into()), (3, "漢".into())]);
        assert!(cmap.contains("3 beginbfchar\n<0001> <0061>\n<0002> <00660069>\n<0003> <6F22>\nendbfchar"));
        let many: Vec<(u16, String)> = (0..150).map(|i| (i, "x".into())).collect();
        assert!(to_unicode(&many).contains("100 beginbfchar") && to_unicode(&many).contains("50 beginbfchar"));
    }

    #[test]
    fn the_cross_reference_table_points_at_each_object() {
        let page = Page {
            content: "BT /F1 12 Tf 72 720 Td <48> Tj ET".into(),
            links: vec![Link { rect: [0.0, 0.0, 10.0, 10.0], url: "https://example.com".into() }],
        };
        let font = FontFile {
            resource: "E1",
            name: "AAAAAA+Test".into(),
            descriptor: Descriptor {
                flags: 34,
                bbox: [0.0, -200.0, 1000.0, 800.0],
                italic_angle: 0.0,
                ascent: 800.0,
                descent: -200.0,
                cap_height: 700.0,
            },
            widths: vec![500.0, 600.0],
            text: vec![(1, "H".into())],
            data: b"\x00\x01binary\xff".to_vec(),
        };
        let pdf =
            write(&[page.clone(), page], &[font], (595.0, 842.0), &Info { title: Some("T".into()), author: None });
        // The font file is the binary in it, as long as its stream says.
        let file = pdf.windows(8).position(|w| w == b"\x00\x01binary").unwrap();
        assert!(pdf[..file].ends_with(b"<< /Length 9 /Length1 9 >>\nstream\n"));
        assert!(pdf[file + 9..].starts_with(b"\nendstream\n"));
        let at = |offset: usize| &pdf[offset..];
        let text = String::from_utf8_lossy(&pdf);
        let xref = text.rfind("startxref\n").unwrap();
        let start: usize = text[xref + 10..].lines().next().unwrap().parse().unwrap();
        // The catalog, pages and metadata; the five standard fonts; the
        // embedded font's five objects; each page, its content and its link.
        assert!(at(start).starts_with(b"xref\n0 20\n"));
        let table = std::str::from_utf8(&pdf[start..]).unwrap();
        for (i, entry) in table.lines().skip(3).take(19).enumerate() {
            let offset: usize = entry[..10].parse().unwrap();
            assert!(at(offset).starts_with(format!("{} 0 obj", i + 1).as_bytes()), "object {}", i + 1);
        }
        assert!(text.contains("/ToUnicode 13 0 R"));
        assert!(text.contains("/F5 8 0 R /E1 9 0 R >> >>"));
        assert!(text.contains("/Count 2"));
        assert!(text.ends_with("%%EOF\n"));
    }
}
