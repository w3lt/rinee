//! Charts and plots: what a chart's source shows of its file, their sizes,
//! and what a document's plots take to draw. What the
//! file holds is checked when it is read (`crate::charts`).

use rinc::Diagnostic;
use rinc::ast::{BlockKind, Document, each_block};

use crate::charts::MAX_SERIES;
use crate::csv::thousands;
use crate::plots::{MAX_DOCUMENT_COST, past_budget};

/// `em` is the body text's size in points, as the PDF measures `em` sizes.
pub(super) fn check(doc: &Document, em: f32, out: &mut Vec<Diagnostic>) {
    each_block(&doc.blocks, &mut |b| {
        let c = match &b.kind {
            BlockKind::Chart(c) => c,
            BlockKind::Plot(p) => return super::images::sizes(&p.width, &p.height, em, out),
            _ => return,
        };
        super::images::sizes(&c.width, &c.height, em, out);
        if c.series.len() > MAX_SERIES {
            let opener = b.span.start..b.span.start + "@chart".len();
            out.push(
                Diagnostic::error(
                    opener,
                    format!("a chart draws at most {MAX_SERIES} series, and this one has {}", c.series.len()),
                )
                .help("split the series between charts"),
            );
        }
        if let Some((message, help)) = problem(&c.path) {
            out.push(Diagnostic::error(c.path_span.clone(), message).help(help));
        }
    });
    for at in past_budget(doc) {
        let most = thousands(MAX_DOCUMENT_COST as usize);
        let d = Diagnostic::error(
            at..at + "@plot".len(),
            format!("this plot may take the document's plots past {most} operations to draw"),
        );
        out.push(d.help("draw fewer functions, or simpler ones, in the document's plots"));
    }
}

/// What is wrong with a chart's path, as far as it shows: none for a CSV
/// file in the document's folder, as an image is, or for no path, which is
/// the compiler's to report.
fn problem(path: &str) -> Option<(&'static str, &'static str)> {
    if path.is_empty() {
        None
    } else if super::images::remote(path) {
        Some(("rinee doesn't fetch data from the web", "save the file beside the document and give its path"))
    } else if crate::rin::own_image_path(path).is_none() {
        Some((
            "a chart's data is a file in the document's folder",
            "give its path from the document, as `data/sales.csv`: no `/` first, `..` or `:`",
        ))
    } else if !path.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("csv")) {
        Some(("a chart reads CSV files", "save the data as CSV, in a file named `….csv`"))
    } else {
        None
    }
}

/// Whether a chart's file may be read: a CSV file in the document's folder,
/// as its path shows.
pub fn readable(path: &str) -> bool {
    !path.is_empty() && problem(path).is_none()
}

#[cfg(test)]
mod tests {
    fn found(src: &str) -> Vec<String> {
        super::super::check(&rinc::analyze(src)).into_iter().map(|d| d.message).collect()
    }

    fn chart(args: &str) -> String {
        format!("@chart({args}, x=\"m\")\n@bar(\"v\")\n@end(chart)\n")
    }

    #[test]
    fn a_charts_file_is_a_csv_file_in_the_documents_folder() {
        assert!(found(&chart("\"data/s.csv\"")).is_empty());
        assert!(found(&chart("\"S.CSV\"")).is_empty());
        assert_eq!(found(&chart("\"https://e.x/s.csv\"")), ["rinee doesn't fetch data from the web"]);
        let outside = "a chart's data is a file in the document's folder";
        assert_eq!(found(&chart("\"../s.csv\"")), [outside]);
        assert_eq!(found(&chart("\"/tmp/s.csv\"")), [outside]);
        assert_eq!(found(&chart("\"C:s.csv\"")), [outside]);
        assert_eq!(found(&chart("\"s.tsv\"")), ["a chart reads CSV files"]);
        assert_eq!(found(&chart("\"csv\"")), ["a chart reads CSV files"]);
        assert!(super::readable("s.csv") && !super::readable("") && !super::readable("../s.csv"));
    }

    #[test]
    fn its_sizes_are_checked_as_an_images() {
        assert_eq!(found(&chart("\"s.csv\", width=\"50\"")), ["`width=\"50\"` isn't a size"]);
        assert!(found(&chart("\"s.csv\", width=\"50%\", height=\"4cm\"")).is_empty());
    }

    #[test]
    fn a_chart_draws_at_most_sixteen_series() {
        let series = |n: usize| (0..n).map(|i| format!("@bar(\"v{i}\")\n")).collect::<String>();
        let src = |n| format!("@chart(\"s.csv\", x=\"m\")\n{}@end(chart)\n", series(n));
        assert!(found(&src(16)).is_empty());
        assert_eq!(found(&src(17)), ["a chart draws at most 16 series, and this one has 17"]);
        let d = super::super::check(&rinc::analyze(src(17).as_str()));
        assert_eq!(&src(17)[d[0].span.clone()], "@chart");
    }
}
