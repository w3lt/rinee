//! Images: their sizes, and what the PDF can draw.

use rinc::Diagnostic;
use rinc::args::quoted;
use rinc::ast::{BlockKind, Document, Size, each_block};

/// `em` is the body text's size in points, as the PDF measures `em` sizes.
pub(super) fn check(doc: &Document, em: f32, out: &mut Vec<Diagnostic>) {
    each_block(&doc.blocks, &mut |b| {
        let BlockKind::Figure(f) = &b.kind else { return };
        sizes(&f.width, &f.height, em, out);
        // A figure without a path is the compiler's to report.
        let (url, at) = (&f.path, f.path_span.clone());
        if url.is_empty() {
            return;
        }
        if remote(url) {
            out.push(
                Diagnostic::error(at, "rinee doesn't fetch images from the web")
                    .help("save the image beside the document and give its path"),
            );
        } else if crate::rin::own_image_path(url).is_none() {
            out.push(
                Diagnostic::error(at, "an image is a file in the document's folder")
                    .help("give its path from the document, as `assets/photo.png`: no `/` first, `..` or `:`"),
            );
        } else if !super::figure_is_drawable(url) {
            out.push(Diagnostic::error(at, "the PDF draws PNG and JPEG images").help("save the image as PNG or JPEG"));
        }
    });
}

/// Checks a figure's `width` and `height` are sizes, `em` the body text's
/// size in points.
pub(super) fn sizes(width: &Option<Size>, height: &Option<Size>, em: f32, out: &mut Vec<Diagnostic>) {
    for (key, size) in [("width", width), ("height", height)] {
        if let Some(size) = size.as_ref().filter(|s| crate::pdf::length(&s.value, em).is_none()) {
            out.push(
                Diagnostic::error(size.span.clone(), format!("`{key}={}` isn't a size", quoted(&size.value)))
                    .help("write a number and a unit: `%` (up to 100), `cm`, `mm`, `in`, `pt`, `em` or `px`"),
            );
        }
    }
}

pub(super) fn remote(url: &str) -> bool {
    url.contains("://") || url.starts_with("data:")
}

/// Whether the PDF can draw the figure `url` names, as far as its address
/// shows: a file beside the document named as a PNG or JPEG.
pub fn drawable(url: &str) -> bool {
    let ext = url.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    !remote(url) && matches!(ext.as_deref(), Some("png" | "jpg" | "jpeg"))
}

#[cfg(test)]
mod tests {
    fn found(src: &str) -> Vec<String> {
        super::super::check(&rinc::analyze(src)).into_iter().map(|d| d.message).collect()
    }

    /// `@img("a.png", …)` with `args` after the path.
    fn img(args: &str) -> String {
        format!("@img(\"a.png\", {args})\n")
    }

    #[test]
    fn a_figure_with_valid_sizes_is_fine() {
        assert!(found("@img(\"a.png\", width=\"60%\") {#fig-a}\n\n@img(\"b.JPG\", height=\"4.5cm\")").is_empty());
    }

    #[test]
    fn sizes_are_checked() {
        assert_eq!(
            found(&img("width=\"50\", height=\"101%\"")),
            ["`width=\"50\"` isn't a size", "`height=\"101%\"` isn't a size"]
        );
    }

    #[test]
    fn a_size_too_large_to_measure_isnt_a_size() {
        let huge = format!("2{}cm", "0".repeat(38));
        assert_eq!(found(&img(&format!("width=\"{huge}\""))), [format!("`width=\"{huge}\"` isn't a size")]);
        assert!(found(&img(&format!("width=\"2{}pt\"", "0".repeat(37)))).is_empty(), "large, but finite");
        let ems = format!("width=\"2{}em\"", "0".repeat(37));
        assert!(found(&img(&ems)).is_empty(), "finite at 11pt");
        assert_eq!(found(&format!("---\nfontsize: 24pt\n---\n{}", img(&ems))), [format!("`{ems}` isn't a size")]);
    }

    #[test]
    fn the_pdf_draws_local_png_and_jpeg_figures() {
        assert_eq!(
            found("@img(\"https://e.x/w.png\")\n\n@img(\"s.svg\")"),
            ["rinee doesn't fetch images from the web", "the PDF draws PNG and JPEG images"]
        );
    }

    #[test]
    fn a_figure_is_a_file_in_the_documents_folder() {
        let outside = "an image is a file in the document's folder";
        assert_eq!(
            found("@img(\"/Users/me/a.png\")\n\n@img(\"../b.png\")\n\n@img(\"//host/share/c.png\")"),
            [outside; 3]
        );
        assert!(found("@img(\"assets/a.png\")").is_empty());
        // Its path is the file's name as written: `%2E` is no dot.
        assert!(found("@img(\"%2E%2E/a.png\")").is_empty());
        // One without a path is the compiler's to report, once.
        assert_eq!(found("@img()"), ["an image starts with its path"]);
    }
}
