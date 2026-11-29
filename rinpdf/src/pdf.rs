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

const CATALOG: usize = 1;
const PAGES: usize = 2;
const INFO: usize = 3;
/// The fonts are the objects from here on, in `Font::ALL`'s order.
const FIRST_FONT: usize = 4;

/// The PDF of `pages`, each `size` (width, height) points.
pub fn write(pages: &[Page], size: (f32, f32), info: &Info) -> Vec<u8> {
    // Each page takes an object for itself, one for its content, and one
    // for each link.
    let mut first = FIRST_FONT + Font::ALL.len();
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
    let mut fonts = String::new();
    for (i, f) in Font::ALL.iter().enumerate() {
        let body = format!("<< /Type /Font /Subtype /Type1 /BaseFont /{} /Encoding /WinAnsiEncoding >>", f.base_name());
        w.object(FIRST_FONT + i, &body);
        let _ = write!(fonts, " /{} {} 0 R", f.resource(), FIRST_FONT + i);
    }

    let (width, height) = size;
    for (page, &id) in pages.iter().zip(&ids) {
        let links: Vec<usize> = (id + 2..id + 2 + page.links.len()).collect();
        let annots: Vec<String> = links.iter().map(|l| format!("{l} 0 R")).collect();
        let body = format!(
            "<< /Type /Page /Parent {PAGES} 0 R /MediaBox [0 0 {} {}] /Resources << /Font <<{fonts} >> >> \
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
    fn the_cross_reference_table_points_at_each_object() {
        let page = Page {
            content: "BT /F1 12 Tf 72 720 Td <48> Tj ET".into(),
            links: vec![Link { rect: [0.0, 0.0, 10.0, 10.0], url: "https://example.com".into() }],
        };
        let pdf = write(&[page.clone(), page], (595.0, 842.0), &Info { title: Some("T".into()), author: None });
        // Everything after the binary marker on the second line is ASCII.
        let body = pdf.windows(7).position(|w| w == b"1 0 obj").unwrap();
        let text = std::str::from_utf8(&pdf[body..]).unwrap();
        let at = |offset: usize| &text[offset - body..];
        let xref = text.rfind("startxref\n").unwrap();
        let start: usize = text[xref + 10..].lines().next().unwrap().parse().unwrap();
        assert!(at(start).starts_with("xref\n0 15\n"));
        for (i, entry) in at(start).lines().skip(3).take(14).enumerate() {
            let offset: usize = entry[..10].parse().unwrap();
            assert!(at(offset).starts_with(&format!("{} 0 obj", i + 1)), "object {}", i + 1);
        }
        assert!(text.contains("/Count 2"));
        assert!(text.ends_with("%%EOF\n"));
    }
}
