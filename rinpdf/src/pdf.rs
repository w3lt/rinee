//! Writes laid-out pages as a PDF file.

use std::collections::BTreeSet;
use std::fmt::Write as _;

/// A page: its content stream and the links on it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    /// PDF content operators. Text in it is written as hex strings of glyph
    /// numbers, so it stays ASCII.
    pub content: String,
    pub links: Vec<Link>,
    /// The opacities its content sets, `n` in 255 as `/A{n} gs`.
    pub opacities: BTreeSet<u8>,
}

/// A rectangle on a page that opens a web address or goes to a place in
/// the document.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    /// Left, bottom, right, top, in points.
    pub rect: [f32; 4],
    pub target: Target,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Url(String),
    /// A page, counting from 0, at `y` points from its bottom.
    Place {
        page: usize,
        y: f32,
    },
}

/// An image embedded in the PDF; page content draws the `n`-th, counting
/// from 0, as `/Im{n + 1}`.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageFile {
    /// Its size in pixels.
    pub width: u32,
    pub height: u32,
    /// Its color space: `/DeviceGray`, `/DeviceRGB` or `/DeviceCMYK`.
    pub color: &'static str,
    /// How its components map to colors, if not as stored.
    pub decode: Option<String>,
    /// Whether `data` is a JPEG file, or else 8-bit pixels.
    pub jpeg: bool,
    pub data: Vec<u8>,
    /// Its opacity, a byte a pixel, if it has some transparency.
    pub alpha: Option<Vec<u8>>,
}

/// A heading, for the reader's outline (bookmarks): its level from 1, its
/// text, and where it is: the page, counting from 0, and how high on it.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub level: u8,
    pub title: String,
    pub page: usize,
    pub y: f32,
}

/// The document's metadata, for the reader's window title and properties.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    pub title: Option<String>,
    pub author: Option<String>,
    /// The language the text is in, such as `en` or `pt-BR`.
    pub lang: Option<String>,
}

/// An OpenType font embedded in the PDF, its glyphs numbered from 0: the
/// numbers page content shows them by.
#[derive(Clone, Debug, PartialEq)]
pub struct FontFile {
    /// The name a page's content selects it by.
    pub resource: &'static str,
    /// Its PostScript name, after the tag that names its subset.
    pub name: String,
    pub descriptor: Descriptor,
    /// The glyphs' widths by their numbers, in order, in thousandths of the
    /// font size.
    pub widths: Vec<(u16, f32)>,
    /// The text glyphs show, for copying and searching.
    pub text: Vec<(u16, String)>,
    /// The font file.
    pub data: Vec<u8>,
    /// Whether its glyphs are CFF outlines (`.otf`) rather than TrueType.
    pub cff: bool,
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
/// The fonts are the objects from here on, `FONT_OBJECTS` each.
const FIRST_FONT: usize = 4;
/// A font's objects: the font, its CID font, descriptor, file and text map.
const FONT_OBJECTS: usize = 5;

/// The PDF of `pages`, each `size` (width, height) points, showing the
/// glyphs of `fonts` and `images`, with an outline of `marks`.
pub fn write(
    pages: &[Page],
    fonts: &[FontFile],
    images: &[ImageFile],
    marks: &[Mark],
    size: (f32, f32),
    info: &Info,
) -> Vec<u8> {
    // The images follow the fonts: each takes an object, and one more for
    // its mask. Each page takes an object for itself, one for its content,
    // and one for each link. The outline follows: its root, then each mark.
    let mut first = FIRST_FONT + FONT_OBJECTS * fonts.len();
    let mut image_ids = Vec::with_capacity(images.len());
    for image in images {
        image_ids.push(first);
        first += 1 + usize::from(image.alpha.is_some());
    }
    let mut ids = Vec::with_capacity(pages.len());
    for p in pages {
        ids.push(first);
        first += 2 + p.links.len();
    }
    let outline = first;
    if !marks.is_empty() {
        first += 1 + marks.len();
    }
    let mut w = Writer { out: b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n".to_vec(), offsets: vec![0; first] };

    let outlines = if marks.is_empty() { String::new() } else { format!(" /Outlines {outline} 0 R") };
    let lang = info.lang.as_deref().map_or(String::new(), |l| format!(" /Lang {}", text_string(l)));
    w.object(CATALOG, &format!("<< /Type /Catalog /Pages {PAGES} 0 R{outlines}{lang} >>"));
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
    for (i, font) in fonts.iter().enumerate() {
        let id = FIRST_FONT + FONT_OBJECTS * i;
        w.font(id, font);
        let _ = write!(resources, " /{} {id} 0 R", font.resource);
    }
    resources.push_str(" >>");
    if !images.is_empty() {
        resources.push_str(" /XObject <<");
        for (i, (image, &id)) in images.iter().zip(&image_ids).enumerate() {
            w.image(id, image);
            let _ = write!(resources, " /Im{} {id} 0 R", i + 1);
        }
        resources.push_str(" >>");
    }

    let (width, height) = size;
    for (page, &id) in pages.iter().zip(&ids) {
        let links: Vec<usize> = (id + 2..id + 2 + page.links.len()).collect();
        let annots: Vec<String> = links.iter().map(|l| format!("{l} 0 R")).collect();
        let (group, states) = transparency(&page.opacities);
        let body = format!(
            "<< /Type /Page /Parent {PAGES} 0 R /MediaBox [0 0 {} {}]{group} /Resources << /Font <<{resources}{states} >> \
             /Contents {} 0 R /Annots [{}] >>",
            num(width),
            num(height),
            id + 1,
            annots.join(" ")
        );
        w.object(id, &body);
        w.stream(id + 1, "", page.content.as_bytes());
        for (link, &lid) in page.links.iter().zip(&links) {
            let [x0, y0, x1, y1] = link.rect.map(num);
            let action = match &link.target {
                Target::Url(url) => format!("/A << /S /URI /URI {} >>", hex(url.as_bytes())),
                Target::Place { page, y } => match ids.get(*page) {
                    Some(p) => format!("/Dest [{p} 0 R /XYZ null {} null]", num(*y)),
                    None => String::new(),
                },
            };
            let body =
                format!("<< /Type /Annot /Subtype /Link /Rect [{x0} {y0} {x1} {y1}] /Border [0 0 0] {action} >>");
            w.object(lid, &body);
        }
    }
    if !marks.is_empty() {
        w.outline(outline, marks, &ids);
    }
    w.finish()
}

/// The entries a page that sets `opacities` needs: its own, naming the colors
/// it blends in, and its resources', the graphics states that set them. A
/// page that sets none needs neither.
fn transparency(opacities: &BTreeSet<u8>) -> (&'static str, String) {
    if opacities.is_empty() {
        return ("", String::new());
    }
    let mut states = String::from(" /ExtGState <<");
    for &n in opacities {
        // Three decimals tell the 256 opacities apart; two would not.
        let opacity = format!("{:.3}", f32::from(n) / 255.0);
        let _ = write!(states, " /A{n} << /ca {opacity} /CA {opacity} >>");
    }
    states.push_str(" >>");
    (" /Group << /S /Transparency /CS /DeviceRGB >>", states)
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

    /// `image` as the object `id`, and its mask, if any, as the next.
    fn image(&mut self, id: usize, image: &ImageFile) {
        let size = format!(" /Width {} /Height {} /BitsPerComponent 8", image.width, image.height);
        let mut dict = format!(" /Type /XObject /Subtype /Image{size} /ColorSpace {}", image.color);
        if let Some(decode) = &image.decode {
            let _ = write!(dict, " /Decode {decode}");
        }
        if image.alpha.is_some() {
            let _ = write!(dict, " /SMask {} 0 R", id + 1);
        }
        if image.jpeg {
            self.stream_as_is(id, &format!(" /Filter /DCTDecode{dict}"), &image.data);
        } else {
            self.stream(id, &dict, &image.data);
        }
        if let Some(alpha) = &image.alpha {
            self.stream(id + 1, &format!(" /Type /XObject /Subtype /Image{size} /ColorSpace /DeviceGray"), alpha);
        }
    }

    /// The outline of `marks` as the objects from `root` on: its root, then
    /// each mark, under the closest mark before it of a lower level. `pages`
    /// are the pages' objects.
    fn outline(&mut self, root: usize, marks: &[Mark], pages: &[usize]) {
        let n = marks.len();
        // Each mark's parent, by index; `n` is the root.
        let parents: Vec<usize> =
            (0..n).map(|i| (0..i).rev().find(|&j| marks[j].level < marks[i].level).unwrap_or(n)).collect();
        let mut children = vec![Vec::new(); n + 1];
        for (i, &p) in parents.iter().enumerate() {
            children[p].push(i);
        }
        // How many marks are under each, all shown open.
        let mut under = vec![0; n + 1];
        for i in (0..n).rev() {
            under[parents[i]] += 1 + under[i];
        }
        let id = |i: usize| if i == n { root } else { root + 1 + i };
        let ends = |i: usize| match (children[i].first(), children[i].last()) {
            (Some(&f), Some(&l)) => format!(" /First {} 0 R /Last {} 0 R /Count {}", id(f), id(l), under[i]),
            _ => String::new(),
        };
        self.object(root, &format!("<< /Type /Outlines{} >>", ends(n)));
        for (i, mark) in marks.iter().enumerate() {
            let siblings = &children[parents[i]];
            let at = siblings.iter().position(|&s| s == i).unwrap_or_default();
            let mut body = format!("<< /Title {} /Parent {} 0 R", text_string(&mark.title), id(parents[i]));
            if at > 0 {
                let _ = write!(body, " /Prev {} 0 R", id(siblings[at - 1]));
            }
            if let Some(&next) = siblings.get(at + 1) {
                let _ = write!(body, " /Next {} 0 R", id(next));
            }
            body += &ends(i);
            if let Some(page) = pages.get(mark.page) {
                let _ = write!(body, " /Dest [{page} 0 R /XYZ null {} null]", num(mark.y));
            }
            body += " >>";
            self.object(id(i), &body);
        }
    }

    /// A stream object: `dict`'s entries, its length and filter added,
    /// then `data`, compressed.
    fn stream(&mut self, id: usize, dict: &str, data: &[u8]) {
        let packed = miniz_oxide::deflate::compress_to_vec_zlib(data, 6);
        self.stream_as_is(id, &format!(" /Filter /FlateDecode{dict}"), &packed);
    }

    /// A stream object: `dict`'s entries, its length added, then `data`.
    fn stream_as_is(&mut self, id: usize, dict: &str, data: &[u8]) {
        self.offsets[id] = self.out.len();
        let head = format!("{id} 0 obj\n<< /Length {}{dict} >>\nstream\n", data.len());
        self.out.extend_from_slice(head.as_bytes());
        self.out.extend_from_slice(data);
        self.out.extend_from_slice(b"\nendstream\nendobj\n");
    }

    /// `font` as the objects from `id` on: a Type 0 font showing glyphs by
    /// their two-byte numbers, its CID font, descriptor, file and the map
    /// from glyphs to text. A CFF font's CIDs are its glyph numbers, as the
    /// subsetter writes it; a TrueType font maps them as they are.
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
        // Runs of consecutive numbers, each its first and its widths.
        let mut widths = String::new();
        let mut next = None;
        for &(code, w) in &font.widths {
            if next != Some(code) {
                if next.is_some() {
                    widths.push_str("] ");
                }
                let _ = write!(widths, "{code} [");
            } else {
                widths.push(' ');
            }
            widths.push_str(&num(w));
            next = code.checked_add(1);
        }
        if next.is_some() {
            widths.push(']');
        }
        let (subtype, gids, file_key) = if font.cff {
            ("CIDFontType0", "", "FontFile3")
        } else {
            ("CIDFontType2", " /CIDToGIDMap /Identity", "FontFile2")
        };
        self.object(
            cid,
            &format!(
                "<< /Type /Font /Subtype /{subtype} /BaseFont /{name} \
                 /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> \
                 /FontDescriptor {descriptor} 0 R /W [{widths}]{gids} >>"
            ),
        );
        let d = &font.descriptor;
        let [x0, y0, x1, y1] = d.bbox.map(num);
        self.object(
            descriptor,
            &format!(
                "<< /Type /FontDescriptor /FontName /{name} /Flags {} /FontBBox [{x0} {y0} {x1} {y1}] \
                 /ItalicAngle {} /Ascent {} /Descent {} /CapHeight {} /StemV 80 /{file_key} {file} 0 R >>",
                d.flags,
                num(d.italic_angle),
                num(d.ascent),
                num(d.descent),
                num(d.cap_height)
            ),
        );
        if font.cff {
            self.stream(file, " /Subtype /OpenType", &font.data);
        } else {
            self.stream(file, &format!(" /Length1 {}", font.data.len()), &font.data);
        }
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
    fn writes_metadata_as_utf16() {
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
    fn writes_images_and_their_masks() {
        let image = |jpeg, alpha| ImageFile {
            width: 2,
            height: 1,
            color: "/DeviceRGB",
            decode: None,
            jpeg,
            data: vec![1, 2, 3, 4, 5, 6],
            alpha,
        };
        let images = [image(true, None), image(false, Some(vec![0, 255]))];
        let pdf = write(&[Page::default()], &[], &images, &[], (595.0, 842.0), &Info::default());
        let text = String::from_utf8_lossy(&pdf);
        // The JPEG is object 4, as it is; the PNG 5, its mask 6; the page 7.
        assert!(text.contains("4 0 obj\n<< /Length 6 /Filter /DCTDecode /Type /XObject /Subtype /Image /Width 2"));
        assert!(text.contains("\x01\x02\x03\x04\x05\x06\nendstream"));
        assert!(text.contains("5 0 obj\n<< /Length"));
        assert!(text.contains("/ColorSpace /DeviceRGB /SMask 6 0 R >>"));
        assert!(text.contains("6 0 obj\n<< /Length"));
        assert!(text.contains("/XObject << /Im1 4 0 R /Im2 5 0 R >> >>"));
    }

    #[test]
    fn a_page_has_the_graphics_states_of_its_opacities() {
        let faded = Page { opacities: [128, 51].into(), ..Page::default() };
        let pdf = write(&[faded, Page::default()], &[], &[], &[], (595.0, 842.0), &Info::default());
        let text = String::from_utf8_lossy(&pdf);
        let pages: Vec<&str> = text.split("/Type /Page ").skip(1).map(|p| p.split("endobj").next().unwrap()).collect();
        assert!(
            pages[0].contains("/ExtGState << /A51 << /ca 0.200 /CA 0.200 >> /A128 << /ca 0.502 /CA 0.502 >> >> >>")
        );
        assert!(pages[0].contains("/Group << /S /Transparency /CS /DeviceRGB >>"));
        assert!(!pages[1].contains("/ExtGState") && !pages[1].contains("/Group"), "{}", pages[1]);
    }

    #[test]
    fn writes_a_cff_font_as_cid_font_type_0() {
        let font = FontFile {
            resource: "F6",
            name: "AAAAAA+Cjk".into(),
            descriptor: Descriptor {
                flags: 6,
                bbox: [0.0; 4],
                italic_angle: 0.0,
                ascent: 880.0,
                descent: -120.0,
                cap_height: 733.0,
            },
            widths: vec![(0, 1000.0)],
            text: vec![],
            data: b"OTTO".to_vec(),
            cff: true,
        };
        let pdf = write(&[Page::default()], &[font], &[], &[], (595.0, 842.0), &Info::default());
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/Subtype /CIDFontType0 /BaseFont /AAAAAA+Cjk"));
        assert!(text.contains("/W [0 [1000]] >>"), "no CIDToGIDMap");
        assert!(text.contains("/FontFile3 7 0 R"));
        assert!(text.contains("/Filter /FlateDecode /Subtype /OpenType >>"));
    }

    #[test]
    fn nests_the_outline_by_level() {
        let mark = |level, title: &str, page| Mark { level, title: title.into(), page, y: 700.0 };
        let marks = [mark(1, "A", 0), mark(2, "B", 0), mark(3, "C", 1), mark(2, "D", 1), mark(1, "E", 1)];
        let pdf = write(&[Page::default(), Page::default()], &[], &[], &marks, (595.0, 842.0), &Info::default());
        let text = String::from_utf8_lossy(&pdf);
        let obj = |id: usize| {
            let start = text.find(&format!("\n{id} 0 obj\n")).unwrap();
            text[start..].split("endobj").next().unwrap().to_owned()
        };
        // Pages are objects 4 and 6; the outline's root is 8, A to E 9 to 13.
        assert!(obj(1).contains("/Outlines 8 0 R"));
        assert!(obj(8).contains("/First 9 0 R /Last 13 0 R /Count 5"));
        assert!(obj(9).contains("/Parent 8 0 R /Next 13 0 R /First 10 0 R /Last 12 0 R /Count 3 /Dest [4 0 R"));
        assert!(obj(10).contains("/Parent 9 0 R /Next 12 0 R /First 11 0 R /Last 11 0 R /Count 1"));
        assert!(obj(11).contains("/Parent 10 0 R /Dest [6 0 R /XYZ null 700 null]"));
        assert!(obj(12).contains("/Parent 9 0 R /Prev 10 0 R /Dest"));
        assert!(obj(13).contains("/Title <FEFF0045> /Parent 8 0 R /Prev 9 0 R /Dest"));
        let none = write(&[Page::default()], &[], &[], &[], (595.0, 842.0), &Info::default());
        assert!(!String::from_utf8_lossy(&none).contains("/Outlines"));
    }

    #[test]
    fn the_cross_reference_table_points_at_each_object() {
        let page = Page {
            content: "BT /F1 12 Tf 72 720 Td <48> Tj ET".into(),
            links: vec![
                Link { rect: [0.0, 0.0, 10.0, 10.0], target: Target::Url("https://example.com".into()) },
                Link { rect: [0.0, 0.0, 10.0, 10.0], target: Target::Place { page: 1, y: 500.0 } },
            ],
            ..Page::default()
        };
        let font = FontFile {
            resource: "F1",
            name: "AAAAAA+Test".into(),
            descriptor: Descriptor {
                flags: 34,
                bbox: [0.0, -200.0, 1000.0, 800.0],
                italic_angle: 0.0,
                ascent: 800.0,
                descent: -200.0,
                cap_height: 700.0,
            },
            widths: vec![(0, 500.0), (1, 600.0), (7, 700.0)],
            text: vec![(1, "H".into())],
            data: b"\x00\x01binary\xff".to_vec(),
            cff: false,
        };
        let pdf = write(
            &[page.clone(), page],
            &[font],
            &[],
            &[],
            (595.0, 842.0),
            &Info { title: Some("T".into()), author: None, lang: Some("vi".into()) },
        );
        // Streams are compressed; the font file is as long as its stream
        // says, and the file's length is the uncompressed one.
        let head = b" /Filter /FlateDecode /Length1 9 >>\nstream\n";
        let file = pdf.windows(head.len()).position(|w| w == head).unwrap() + head.len();
        let head = String::from_utf8_lossy(&pdf[..file]);
        let length: usize = head.rsplit("/Length ").next().unwrap().split(' ').next().unwrap().parse().unwrap();
        assert!(pdf[file + length..].starts_with(b"\nendstream\n"));
        assert_eq!(
            miniz_oxide::inflate::decompress_to_vec_zlib(&pdf[file..file + length]).unwrap(),
            b"\x00\x01binary\xff"
        );
        let at = |offset: usize| &pdf[offset..];
        let text = String::from_utf8_lossy(&pdf);
        let xref = text.rfind("startxref\n").unwrap();
        let start: usize = text[xref + 10..].lines().next().unwrap().parse().unwrap();
        // The catalog, pages and metadata; the font's five objects; each
        // page, its content and its two links.
        assert!(at(start).starts_with(b"xref\n0 17\n"));
        let table = std::str::from_utf8(&pdf[start..]).unwrap();
        for (i, entry) in table.lines().skip(3).take(16).enumerate() {
            let offset: usize = entry[..10].parse().unwrap();
            assert!(at(offset).starts_with(format!("{} 0 obj", i + 1).as_bytes()), "object {}", i + 1);
        }
        assert!(text.contains("/ToUnicode 8 0 R"));
        assert!(text.contains("/Resources << /Font << /F1 4 0 R >> >>"));
        assert!(text.contains("/Count 2"));
        assert!(text.contains("/Lang <FEFF00760069>"), "the language");
        assert!(text.contains("/W [0 [500 600] 7 [700]]"), "widths in runs of numbers");
        assert!(text.contains("/A << /S /URI /URI <68747470"), "a web link");
        assert!(text.contains("/Dest [13 0 R /XYZ null 500 null]"), "a link to the second page");
        assert!(text.ends_with("%%EOF\n"));
    }
}
