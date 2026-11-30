//! What Word and PDF files take from beside the document: its images (PNG,
//! JPEG and GIF for Word; PNG and JPEG for PDF), and for PDF the font its
//! front matter names. Formulas stay as their source.

use std::path::Path;

use rinee_core::docx::{DocxImage, DocxResources};
use rinee_core::pdf::{Family, PdfResources};

/// The images of a document in `root`.
pub struct Images<'a> {
    pub root: &'a Path,
}

impl Images<'_> {
    /// The file a local image URL names; web images are not fetched.
    fn read(&self, url: &str) -> Option<Vec<u8>> {
        if url.contains("://") {
            return None;
        }
        std::fs::read(self.root.join(rinee_core::rin::local_path(url))).ok()
    }
}

impl DocxResources for Images<'_> {
    fn image(&self, url: &str) -> Option<DocxImage> {
        let bytes = self.read(url)?;
        let (format, width, height) = format_and_size(&bytes)?;
        Some(DocxImage { bytes, format, width, height })
    }
}

impl PdfResources for Images<'_> {
    fn image(&self, url: &str) -> Option<Vec<u8>> {
        self.read(url)
    }

    fn font(&self, family: &str) -> Option<Family> {
        crate::fonts::find(self.root, family)
    }
}

/// An image's format, as Word names it, and its size in pixels, from its
/// header; `None` for other formats.
fn format_and_size(data: &[u8]) -> Option<(&'static str, u32, u32)> {
    let be = |i: usize, n: usize| data.get(i..i + n).map(|b| b.iter().fold(0, |v, &b| v << 8 | u32::from(b)));
    let le16 = |i: usize| data.get(i..i + 2).map(|b| u32::from(b[0]) | u32::from(b[1]) << 8);
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(("png", be(16, 4)?, be(20, 4)?));
    }
    if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        return Some(("gif", le16(6)?, le16(8)?));
    }
    if !data.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    // JPEG: segments of a marker and a length, until a start of frame.
    let mut i = 2;
    while data.get(i) == Some(&0xff) {
        let marker = *data.get(i + 1)?;
        // C4, C8 and CC are tables, not frames.
        if (0xc0..=0xcf).contains(&marker) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
            return Some(("jpeg", be(i + 7, 2)?, be(i + 5, 2)?));
        }
        i += 2 + usize::try_from(be(i + 2, 2)?).ok()?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_sizes_from_headers() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend([0, 0, 1, 44, 0, 0, 0, 200]);
        assert_eq!(format_and_size(&png), Some(("png", 300, 200)));
        assert_eq!(format_and_size(b"GIF89a\x40\x01\xf0\x00"), Some(("gif", 320, 240)));
        // An APP0 segment, then a baseline frame 480 high and 640 wide.
        let jpeg = [0xff, 0xd8, 0xff, 0xe0, 0, 4, 0, 0, 0xff, 0xc0, 0, 11, 8, 0x01, 0xe0, 0x02, 0x80, 3, 0, 0, 0];
        assert_eq!(format_and_size(&jpeg), Some(("jpeg", 640, 480)));
        assert_eq!(format_and_size(b"<svg/>"), None);
        assert_eq!(format_and_size(&[0xff, 0xd8, 0xff]), None);
    }
}
