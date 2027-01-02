//! Colors, see-through ones too, are the same in the editor and the PDF.

mod read;

use rinee_core::charts::draw;
use rinee_core::csv::{Snapshot, Unread};
use rinee_core::export::ChartRequest;
use rinee_core::html::{NoResources, render};
use rinee_core::pdf::{Paper, PdfResources, to_pdf, to_pdf_with};
use rinee_core::session::ResourceContext;

const SALES: &[u8] = b"x,v,w\n1,2,3\n2,3,1\n";

struct Sales;

impl PdfResources for Sales {
    fn image(&self, _: &str) -> Option<Vec<u8>> {
        None
    }

    fn data(&self, _: &str, _: usize) -> Result<Vec<u8>, Unread> {
        Ok(SALES.to_vec())
    }
}

/// `src` as the editor shows it, and the colors its PDF's page is drawn in.
fn both(src: &str) -> (String, Vec<[u8; 4]>) {
    let analysis = rinc::analyze(src);
    let html = render(src, analysis.document(), 0..0, &NoResources).into_iter().map(|b| b.html).collect();
    (html, read::pages(&to_pdf(&analysis).unwrap().pdf).remove(0).colors)
}

#[test]
fn text_and_backgrounds_are_as_opaque_in_the_pdf_as_in_the_editor() {
    for (hex, color) in [
        ("#ff000080", [255, 0, 0, 128]),
        ("#0000ff33", [0, 0, 255, 51]),
        ("#00ff00", [0, 255, 0, 255]),
        ("#ff000001", [255, 0, 0, 1]),
        ("#ff0000fe", [255, 0, 0, 254]),
    ] {
        let (html, colors) = both(&format!("a\n\n{{{hex}}}text{{/}}"));
        assert!(html.contains(&format!("style=\"color:{hex}\"")), "{html}");
        assert!(colors.contains(&color), "{hex}: {colors:?}");

        let (html, colors) = both(&format!("a\n\n{{bg:{hex}}}text{{/}}"));
        assert!(html.contains(&format!("style=\"background-color:{hex}")), "{html}");
        assert!(colors.contains(&color), "{hex}: {colors:?}");
    }
}

#[test]
fn a_charts_series_are_as_opaque_in_the_pdf_as_in_the_editor() {
    let read = Snapshot::read(["a.csv"], &Snapshot::default(), 1, |_: &str, _| Ok(SALES.to_vec()), || true).unwrap();
    for (kind, paint) in [("bar", "fill"), ("line", "stroke"), ("scatter", "fill")] {
        let series = format!("@{kind}(\"v\", color=\"#ff000080\")\n@{kind}(\"w\", color=\"#0000ff\")");
        let source = format!("@chart(\"a.csv\", x=\"x\")\n{series}\n@end(chart)\n");
        let pdf = to_pdf_with(&rinc::analyze(source.as_str()), &Sales).unwrap().pdf;
        let colors = read::pages(&pdf).remove(0).colors;
        let request =
            ChartRequest { context: ResourceContext::new(None), font: None, paper: Paper::A4, em: 11.0, source };
        let svg = draw(&request, |path| read.get(path).cloned(), None).unwrap().unwrap().html;

        for (hex, color) in [("#ff000080", [255, 0, 0, 128]), ("#0000ff", [0, 0, 255, 255])] {
            assert!(svg.contains(&format!("{paint}=\"{hex}\"")), "{kind}: {svg}");
            let drawn = svg.matches(&format!("\"{hex}\"")).count();
            assert_eq!(colors.iter().filter(|c| **c == color).count(), drawn, "{kind} {hex}: {colors:?}");
        }
    }
}
