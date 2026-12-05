//! What the PDF takes from beside the document: its images (PNG and
//! JPEG) and the font its front matter names.

use std::path::Path;

use rinee_core::pdf::{Family, PdfResources};

/// The files beside a document in `root`.
pub struct Beside<'a> {
    pub root: &'a Path,
}

impl PdfResources for Beside<'_> {
    /// The document's own file a local image URL names, as large as the
    /// editor shows; web images are not fetched, and files outside the
    /// document's folder are not read.
    fn image(&self, url: &str) -> Option<Vec<u8>> {
        crate::files::read_image(&crate::files::own_file(self.root, url).ok()?).ok()
    }

    fn font(&self, family: &str) -> Option<Family> {
        crate::fonts::find(self.root, family)
    }
}
