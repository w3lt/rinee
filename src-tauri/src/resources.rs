//! What the PDF takes from beside the document: its images (PNG and
//! JPEG), its charts' data files and the font its front matter names.

use rinee_core::pdf::{Family, PdfResources};

use crate::files;

/// The files beside the document at `doc_path`, if it is saved.
pub struct Beside<'a> {
    doc_path: Option<&'a str>,
    patience: files::Patience,
}

impl<'a> Beside<'a> {
    pub fn new(doc_path: Option<&'a str>) -> Beside<'a> {
        Beside { doc_path, patience: files::Patience::default() }
    }
}

impl PdfResources for Beside<'_> {
    /// The document's own file a local image URL names, as large as the
    /// editor shows; web images are not fetched, and files outside the
    /// document's folder, or of a document not saved, are not read.
    fn image(&self, url: &str) -> Option<Vec<u8>> {
        let root = files::document_folder(self.doc_path)?;
        let (found, file) = files::own_file(root, url).ok()?;
        files::read_image(&found, file).ok()
    }

    /// The document's own file a chart's path names, read no further than
    /// rinee reads one.
    fn data(&self, path: &str, most: usize) -> Result<Vec<u8>, rinee_core::csv::Unread> {
        files::read_data(self.doc_path, path, most, &self.patience)
    }

    fn font(&self, family: &str) -> Option<Family> {
        crate::fonts::find(&files::document_root(self.doc_path), family)
    }
}
