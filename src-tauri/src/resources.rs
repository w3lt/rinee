//! What the PDF takes from beside the document: its images (PNG and
//! JPEG) and the font its front matter names.

use std::path::Path;

use rinee_core::pdf::{Family, PdfResources};

/// The files beside a document in `root`.
pub struct Beside<'a> {
    pub root: &'a Path,
}

impl PdfResources for Beside<'_> {
    /// The file a local image URL names, read as the editor reads one: a
    /// file, up to its size limit. Web images are not fetched.
    fn image(&self, url: &str) -> Option<Vec<u8>> {
        if url.contains("://") {
            return None;
        }
        crate::files::read_image(&self.root.join(rinee_core::rin::local_path(url))).ok()
    }

    fn font(&self, family: &str) -> Option<Family> {
        crate::fonts::find(self.root, family)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pipe has no end to read to: the PDF says it can't read it.
    #[cfg(unix)]
    #[test]
    fn a_pipe_is_not_drawn() {
        let root = std::env::temp_dir().join(format!("rinee-resources-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        assert!(std::process::Command::new("mkfifo").arg(root.join("pipe.png")).status().unwrap().success());
        std::fs::write(root.join("a b.png"), b"png").unwrap();
        let beside = Beside { root: &root };
        assert_eq!(beside.image("a%20b.png").as_deref(), Some(&b"png"[..]));
        assert_eq!(beside.image("pipe.png"), None);
        std::fs::remove_dir_all(root).ok();
    }
}
