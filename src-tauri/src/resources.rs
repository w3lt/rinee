//! What the PDF takes from beside the document: its images (PNG and
//! JPEG) and the font its front matter names.

use std::path::Path;

use rinee_core::pdf::{Family, PdfResources};

/// The files beside a document in `root`.
pub struct Beside<'a> {
    pub root: &'a Path,
}

impl PdfResources for Beside<'_> {
    /// The file a local image URL names; web images are not fetched.
    fn image(&self, url: &str) -> Option<Vec<u8>> {
        if url.contains("://") {
            return None;
        }
        std::fs::read(self.root.join(rinee_core::rin::local_path(url))).ok()
    }

    fn font(&self, family: &str) -> Option<Family> {
        crate::fonts::find(self.root, family)
    }
}
