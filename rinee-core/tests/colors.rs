//! Colors, see-through ones too, are the same in the editor and the PDF.

mod read;

use rinee_core::html::{NoResources, render};
use rinee_core::pdf::to_pdf;

/// `src` as the editor shows it, and the colors its PDF's page is drawn in.
fn both(src: &str) -> (String, Vec<[u8; 4]>) {
    let analysis = rinc::analyze(src);
    let html = render(src, analysis.document(), 0..0, &NoResources).into_iter().map(|b| b.html).collect();
    (html, read::pages(&to_pdf(&analysis).unwrap().pdf).remove(0).colors)
}

#[test]
fn text_and_backgrounds_are_as_opaque_in_the_pdf_as_in_the_editor() {
    for (hex, color) in [("#ff000080", [255, 0, 0, 128]), ("#0000ff33", [0, 0, 255, 51]), ("#00ff00", [0, 255, 0, 255])]
    {
        let (html, colors) = both(&format!("a\n\n{{{hex}}}text{{/}}"));
        assert!(html.contains(&format!("style=\"color:{hex}\"")), "{html}");
        assert!(colors.contains(&color), "{hex}: {colors:?}");

        let (html, colors) = both(&format!("a\n\n{{bg:{hex}}}text{{/}}"));
        assert!(html.contains(&format!("style=\"background-color:{hex}")), "{html}");
        assert!(colors.contains(&color), "{hex}: {colors:?}");
    }
}
