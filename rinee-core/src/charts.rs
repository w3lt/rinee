//! Charts and their data: a chart's CSV file read and checked against the
//! chart, and the chart lowered to rinpdf's, which lays it out and draws
//! it for the PDF and, as SVG, for the editor.
//!
//! What a chart's source alone shows is checked with the rest of the
//! document (`diagnostics`); what its file shows is checked here, when it
//! is read. A problem with the file is reported at the path's string, and
//! one with a column at the string naming it.

use rinc::Diagnostic;
use rinc::ast::{Axis, Chart, Quoted, Series, SeriesKind};
use rinpdf::doc as pdf;

use std::sync::Arc;

use crate::csv::{self, NotANumber, Snapshot, Source, Table, Unread, shortened, thousands};
use crate::tables::Cost;

/// The most series a chart draws.
pub const MAX_SERIES: usize = 16;
/// The most marks a chart draws: a bar or a point for each row of each
/// series, or a pie's slices.
pub const MAX_MARKS: usize = 20_000;
/// The most entries a legend lists: a pie's categories.
pub const MAX_LEGEND: usize = 64;

/// `chart` drawn from `data`, its file as read, for rinpdf, its sizes'
/// `em` that many points; or what is wrong with the file for the chart. A
/// chart whose source has errors, which the document's check reports, is
/// not lowered, and nothing more is said of it.
pub fn lower(chart: &Chart, data: &Result<Table, Unread>, em: f32) -> Result<pdf::Chart, Vec<Diagnostic>> {
    let Some(axis) = &chart.axis else { return Err(Vec::new()) };
    let pie = matches!(axis, Axis::Category(_));
    let points = chart.series.first().is_some_and(|s| s.kind == SeriesKind::Scatter);
    let written = !chart.series.is_empty()
        && !axis.column().value.is_empty()
        && chart.series.iter().all(|s| {
            (s.kind == SeriesKind::Pie) == pie
                && (s.kind == SeriesKind::Scatter) == points
                && !s.column.value.is_empty()
        })
        && (!pie || chart.series.len() == 1);
    if !written {
        return Err(Vec::new());
    }
    let table = data.as_ref().map_err(|why| vec![why.diagnostic(&chart.path, chart.path_span.clone())])?;
    let file = File { chart, table };
    let rows = table.rows();
    if rows == 0 {
        let d = file.error(format!("`{}` has no rows after its header", chart.path));
        return Err(vec![d.help("a chart draws the rows under the one naming the columns")]);
    }
    let marks = if pie { rows } else { rows.saturating_mul(chart.series.len()) };
    if pie && rows > MAX_LEGEND {
        return Err(vec![file.error(format!(
            "`{}` has {} rows, and a pie lists at most {MAX_LEGEND} categories",
            chart.path,
            thousands(rows)
        ))]);
    }
    if marks > MAX_MARKS {
        return Err(vec![file.error(format!(
            "`{}` has {} rows: the chart would draw {} marks, and it draws at most {}",
            chart.path,
            thousands(rows),
            thousands(marks),
            thousands(MAX_MARKS)
        ))]);
    }
    let mut errors = Vec::new();
    let mut column = |q: &Quoted| table.find(q, &chart.path).map_err(|d| errors.push(d)).ok();
    let x = column(axis.column());
    let columns: Vec<Option<usize>> = chart.series.iter().map(|s| column(&s.column)).collect();
    let text = |q: &Option<Quoted>| q.as_ref().map(|q| q.value.clone());
    let (xlabel, ylabel) = (text(&chart.xlabel), text(&chart.ylabel));
    // A series' name in the legend, its column's by default, and its own
    // color if it has one.
    let label = |s: &Series| s.label.as_ref().unwrap_or(&s.column).value.clone();
    let color = |s: &Series| s.color.as_ref().map(|(c, _)| [c.r, c.g, c.b, c.a]);
    let plot = if pie {
        let categories = x.and_then(|x| file.categories(axis.column(), x).map_err(|d| errors.push(d)).ok());
        let values = columns[0].and_then(|c| file.slices(&chart.series[0].column, c).map_err(|d| errors.push(d)).ok());
        categories.zip(values).map(|(categories, values)| pdf::Plot::Pie { categories, values })
    } else if points {
        let xs = x.and_then(|x| file.numbers(axis.column(), x).map_err(|d| errors.push(d)).ok());
        let series = file.series(&columns, &mut errors);
        xs.map(|xs| pdf::Plot::Scatter {
            series: series
                .into_iter()
                .map(|(s, values)| pdf::Points {
                    label: label(s),
                    color: color(s),
                    // A point for each row with a value.
                    points: xs.iter().zip(values).filter_map(|(&x, y)| Some((x, y?))).collect(),
                })
                .collect(),
            xlabel,
            ylabel,
        })
    } else {
        let categories = x.and_then(|x| file.categories(axis.column(), x).map_err(|d| errors.push(d)).ok());
        let series = file.series(&columns, &mut errors);
        categories.map(|categories| pdf::Plot::Cartesian {
            categories,
            series: series
                .into_iter()
                .map(|(s, values)| pdf::Series {
                    mark: if s.kind == SeriesKind::Bar { pdf::Mark::Bar } else { pdf::Mark::Line },
                    label: label(s),
                    color: color(s),
                    values,
                })
                .collect(),
            xlabel,
            ylabel,
        })
    };
    match plot {
        Some(plot) if errors.is_empty() => {
            let size = |s: &Option<rinc::ast::Size>| s.as_ref().and_then(|s| crate::pdf::length(&s.value, em));
            Ok(pdf::Chart { plot, width: size(&chart.width), height: size(&chart.height) })
        }
        _ => Err(errors),
    }
}

/// Whether a category `chart` draws from its file in `data` has `c` in it.
/// Points stand at numbers, so they have none.
pub(crate) fn category_has(chart: &Chart, data: &Snapshot, c: char) -> bool {
    let points = chart.series.first().is_some_and(|s| s.kind == SeriesKind::Scatter);
    let Some(axis) = chart.axis.as_ref().filter(|_| !points) else { return false };
    let Some(Ok(table)) = data.get(&chart.path).map(|s| &s.table) else { return false };
    table.column(&axis.column().value).is_ok_and(|x| (0..table.rows()).any(|row| table.cell(row, x).contains(c)))
}

/// What a chart, a plot or a table with a file shows.
#[derive(Debug, PartialEq)]
pub struct Drawing {
    pub html: String,
    pub warnings: Vec<Diagnostic>,
    /// What a table takes of its document's budget.
    pub cost: Cost,
    /// A table's columns, by their names in the file.
    pub columns: Vec<String>,
}

/// A drawing, or what keeps it from being made.
pub type Drawn = Result<Drawing, Vec<Diagnostic>>;

/// The chart or plot `request` holds drawn as SVG, as the PDF draws it, its
/// text in `font` (the front matter's), or the rows of the table it holds,
/// a chart or table from its file as `held` has it; with a plot's sampling
/// warnings. Or what is wrong with the file, at places in the request's
/// source. `None` if `held` hasn't the file. Any other source, or one with
/// errors of its own, has nothing to draw and nothing more to say: the
/// document's check says what is wrong with it.
pub fn draw(
    request: &crate::export::ChartRequest,
    held: impl FnOnce(&str) -> Option<Arc<Source>>,
    font: Option<&pdf::Family>,
) -> Option<Drawn> {
    use rinc::ast::{Block, BlockKind};
    let analysis = rinc::analyze(request.source.as_str());
    let lowered = match &analysis.document().blocks[..] {
        [Block { kind: BlockKind::Chart(chart), .. }] => {
            if !crate::diagnostics::data_is_readable(&chart.path) {
                return Some(Err(Vec::new()));
            }
            lower(chart, &held(&chart.path)?.table, request.em).map(|chart| (chart, Vec::new()))
        }
        [Block { kind: BlockKind::Table(table), .. }] => {
            let file = table.file().filter(|f| crate::diagnostics::data_is_readable(&f.path));
            let Some(file) = file else { return Some(Err(Vec::new())) };
            return Some(crate::tables::html(table, file, &held(&file.path)?.table));
        }
        [Block { kind: BlockKind::Plot(plot), .. }] => crate::plots::lower(plot, request.em).ok_or_else(Vec::new),
        _ => Err(Vec::new()),
    };
    let opener = request.source.find('(').unwrap_or(0);
    Some(lowered.and_then(|(chart, warnings)| {
        rinpdf::chart_svg(&chart, request.paper, Some(request.em), font)
            .map(|html| Drawing { html, warnings, cost: Cost::default(), columns: Vec::new() })
            .map_err(|e| vec![Diagnostic::error(0..opener, e.to_string())])
    }))
}

/// A chart's file, read.
struct File<'a> {
    chart: &'a Chart,
    table: &'a Table,
}

impl File<'_> {
    fn path(&self) -> &str {
        &self.chart.path
    }

    /// An error with the file, at its path.
    fn error(&self, message: String) -> Diagnostic {
        Diagnostic::error(self.chart.path_span.clone(), message)
    }

    /// The cells of column `c`, one a row.
    fn cells(&self, c: usize) -> impl Iterator<Item = &str> {
        (0..self.table.rows()).map(move |row| self.table.cell(row, c))
    }

    /// The categories, in column `c` of each row.
    fn categories(&self, name: &Quoted, c: usize) -> Result<Vec<String>, Diagnostic> {
        let categories: Vec<String> = self.cells(c).map(str::to_owned).collect();
        match categories.iter().position(String::is_empty) {
            Some(i) => Err(self.at_row(name, i, format!("has no `{}`", name.value)).help("name each row's category")),
            None => Ok(categories),
        }
    }

    /// Points' numbers along x, in column `c`: a number in each row.
    fn numbers(&self, name: &Quoted, c: usize) -> Result<Vec<f64>, Diagnostic> {
        let mut numbers = Vec::with_capacity(self.table.rows());
        for (i, text) in self.cells(c).enumerate() {
            match csv::number(text).map_err(|e| self.not_a_number(name, i, text, e))? {
                Some(n) => numbers.push(n),
                None => {
                    let d = self.at_row(name, i, format!("has no `{}`", name.value));
                    return Err(d.help("give each row a number in it, where its points stand"));
                }
            }
        }
        Ok(numbers)
    }

    /// The values of each of the chart's series whose column, `columns`
    /// in order, was found; what is wrong with one goes to `errors`, and
    /// it is left out.
    fn series(&self, columns: &[Option<usize>], errors: &mut Vec<Diagnostic>) -> Vec<(&Series, Vec<Option<f64>>)> {
        let found = self.chart.series.iter().zip(columns).filter_map(|(s, c)| Some((s, (*c)?)));
        found.filter_map(|(s, c)| self.values(&s.column, c).map_err(|d| errors.push(d)).ok().map(|v| (s, v))).collect()
    }

    /// A Cartesian series' values, in column `c`: a number, or none.
    fn values(&self, name: &Quoted, c: usize) -> Result<Vec<Option<f64>>, Diagnostic> {
        let mut values = Vec::with_capacity(self.table.rows());
        for (i, text) in self.cells(c).enumerate() {
            values.push(csv::number(text).map_err(|e| self.not_a_number(name, i, text, e))?);
        }
        if values.iter().all(Option::is_none) {
            let message = format!("`{}` has no values in `{}`", name.value, self.path());
            return Err(Diagnostic::error(name.span.clone(), message).help("a series draws at least one value"));
        }
        Ok(values)
    }

    /// A pie's values, in column `c`: each a number, 0 or more, and not all 0.
    fn slices(&self, name: &Quoted, c: usize) -> Result<Vec<f64>, Diagnostic> {
        let slice = "each slice of a pie has a value of 0 or more";
        let mut values = Vec::with_capacity(self.table.rows());
        for (i, text) in self.cells(c).enumerate() {
            let value = match csv::number(text).map_err(|e| self.not_a_number(name, i, text, e))? {
                None => return Err(self.at_row(name, i, format!("has no `{}`", name.value)).help(slice)),
                Some(v) if v < 0.0 => {
                    let message = format!("has `{}` in `{}`, below 0", shortened(text), name.value);
                    return Err(self.at_row(name, i, message).help(slice));
                }
                Some(v) => v,
            };
            values.push(value);
        }
        if values.iter().all(|v| *v == 0.0) {
            let message = format!("`{}` adds up to 0 in `{}`", name.value, self.path());
            return Err(Diagnostic::error(name.span.clone(), message).help("a pie divides a total above 0"));
        }
        Ok(values)
    }

    fn not_a_number(&self, name: &Quoted, i: usize, text: &str, why: NotANumber) -> Diagnostic {
        let column = &name.value;
        match why {
            NotANumber::Text => self
                .at_row(name, i, format!("has `{}` in `{column}`, which isn't a number", shortened(text)))
                .help("write a number as `12`, `-3.5` or `2.5e6`: no spaces, separators or `,` for the point"),
            NotANumber::TooLarge => {
                self.at_row(name, i, format!("has `{}` in `{column}`, too large a number", shortened(text)))
            }
        }
    }

    /// An error with row `i` (of the rows after the header), at the string
    /// naming the column.
    fn at_row(&self, name: &Quoted, i: usize, says: String) -> Diagnostic {
        Diagnostic::error(name.span.clone(), format!("row {} of `{}` {says}", i + 2, self.path()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The chart `src` holds, lowered with `csv`; or its errors' messages.
    fn lowered(src: &str, csv: &str) -> Result<pdf::Chart, Vec<String>> {
        let analysis = rinc::analyze(src);
        let rinc::ast::BlockKind::Chart(chart) = &analysis.document().blocks[0].kind else { panic!("{src}") };
        lower(chart, &csv::parse(csv.as_bytes()).map_err(Unread::Malformed), 11.0)
            .map_err(|ds| ds.into_iter().map(|d| d.message).collect())
    }

    /// The same, with the source of each error.
    fn located(src: &str, csv: &str) -> Vec<(String, String)> {
        let analysis = rinc::analyze(src);
        let rinc::ast::BlockKind::Chart(chart) = &analysis.document().blocks[0].kind else { panic!("{src}") };
        lower(chart, &csv::parse(csv.as_bytes()).map_err(Unread::Malformed), 11.0)
            .unwrap_err()
            .into_iter()
            .map(|d| (src[d.span].to_owned(), d.message))
            .collect()
    }

    const SALES: &str = "month,revenue,costs\nJan,10,4\nFeb,,6\nMar,12.5,\n";

    #[test]
    fn a_cartesian_chart_takes_its_columns() {
        let src = "@chart(\"s.csv\", x=\"month\", xlabel=\"Month\", width=\"50%\")\n\
                   @bar(\"revenue\")\n@line(\"costs\", label=\"Costs\", color=\"red\")\n@end(chart)\n";
        let chart = lowered(src, SALES).unwrap();
        let pdf::Plot::Cartesian { categories, series, xlabel, ylabel } = chart.plot else { panic!() };
        assert_eq!(categories, ["Jan", "Feb", "Mar"]);
        assert_eq!((xlabel.as_deref(), ylabel), (Some("Month"), None));
        assert_eq!(series[0].label, "revenue", "a series is named after its column");
        assert_eq!((series[0].mark, series[0].color), (pdf::Mark::Bar, None));
        assert_eq!(series[0].values, [Some(10.0), None, Some(12.5)], "an empty cell is a missing value");
        assert_eq!((series[1].label.as_str(), series[1].mark), ("Costs", pdf::Mark::Line));
        assert_eq!(series[1].color, Some([255, 0, 0, 255]));
        assert_eq!((chart.width, chart.height), (Some(pdf::Length::Percent(50.0)), None));
    }

    const BENCH: &str = "size,fast,slow\n100,1.5,\n1e3,2,30\n10,,4\n";

    #[test]
    fn a_scatter_chart_takes_points_at_the_numbers_in_x() {
        let src = "@chart(\"b.csv\", x=\"size\", xlabel=\"Size\", ylabel=\"ms\")\n\
                   @scatter(\"fast\")\n@scatter(\"slow\", label=\"Slow\", color=\"red\")\n@end(chart)\n";
        let chart = lowered(src, BENCH).unwrap();
        let pdf::Plot::Scatter { series, xlabel, ylabel } = chart.plot else { panic!("{:?}", chart.plot) };
        assert_eq!((xlabel.as_deref(), ylabel.as_deref()), (Some("Size"), Some("ms")));
        assert_eq!((series[0].label.as_str(), series[0].color), ("fast", None));
        assert_eq!(series[0].points, [(100.0, 1.5), (1000.0, 2.0)], "a point for each row with a value");
        assert_eq!((series[1].label.as_str(), series[1].color), ("Slow", Some([255, 0, 0, 255])));
        assert_eq!(series[1].points, [(1000.0, 30.0), (10.0, 4.0)], "in the file's order");
    }

    #[test]
    fn points_stand_at_a_number_in_every_row() {
        let src = "@chart(\"b.csv\", x=\"size\")\n@scatter(\"fast\")\n@scatter(\"slow\")\n@end(chart)\n";
        assert_eq!(
            located(src, "size,fast,slow\n1,2,3\n,4,5\nten,6,x\n"),
            [
                ("\"size\"".into(), "row 3 of `b.csv` has no `size`".into()),
                ("\"slow\"".into(), "row 4 of `b.csv` has `x` in `slow`, which isn't a number".into()),
            ]
        );
        assert_eq!(
            lowered(src, "size,fast,slow\n1,2,3\nten,4,5\n").unwrap_err(),
            ["row 3 of `b.csv` has `ten` in `size`, which isn't a number"]
        );
        assert_eq!(lowered(src, "size,fast,slow\n1,2,\n2,3,\n").unwrap_err(), ["`slow` has no values in `b.csv`"]);
        let three = "@chart(\"b.csv\", x=\"n\")\n@scatter(\"a\")\n@scatter(\"b\")\n@scatter(\"c\")\n@end(chart)\n";
        let rows = |n: usize| format!("n,a,b,c\n{}", (0..n).map(|i| format!("{i},1,2,3\n")).collect::<String>());
        assert!(lowered(three, &rows(MAX_MARKS / 3)).is_ok());
        assert_eq!(
            lowered(three, &rows(MAX_MARKS / 3 + 1)).unwrap_err(),
            ["`b.csv` has 6,667 rows: the chart would draw 20,001 marks, and it draws at most 20,000"]
        );
    }

    #[test]
    fn a_pie_takes_its_categories_and_values() {
        let src = "@chart(\"b.csv\", category=\"team\")\n@pie(\"amount\")\n@end(chart)\n";
        let chart = lowered(src, "team,amount\nA,3\nB,0\nC,1e2\n").unwrap();
        let pdf::Plot::Pie { categories, values } = chart.plot else { panic!() };
        assert_eq!((categories, values), (vec!["A".to_owned(), "B".into(), "C".into()], vec![3.0, 0.0, 100.0]));
    }

    #[test]
    fn columns_are_found_by_their_exact_name_once() {
        let src = "@chart(\"s.csv\", x=\"Month\")\n@bar(\"revenue\")\n@bar(\"profit\")\n@end(chart)\n";
        assert_eq!(
            located(src, SALES),
            [
                ("\"Month\"".into(), "`s.csv` has no column `Month`".into()),
                ("\"profit\"".into(), "`s.csv` has no column `profit`".into()),
            ]
        );
        let src = "@chart(\"s.csv\", x=\"m\")\n@bar(\"v\")\n@end(chart)\n";
        assert_eq!(lowered(src, "m,v,v\na,1,2\n").unwrap_err(), ["`s.csv` has two columns `v`"]);
        // A column named twice but not charted is no matter.
        assert!(lowered(src, "m,v,w,w\na,1,2,3\n").is_ok());
    }

    #[test]
    fn a_malformed_file_is_an_error_at_its_path() {
        let src = "@chart(\"s.csv\", x=\"m\")\n@bar(\"v\")\n@end(chart)\n";
        assert_eq!(
            located(src, "m,v\na\n"),
            [("\"s.csv\"".into(), "in `s.csv`, row 2 has 1 field; the header has 2".into())]
        );
        assert_eq!(
            located(src, "m,v\n"),
            [("\"s.csv\"".into(), "`s.csv` has no rows after its header".into())],
            "a chart draws rows"
        );
    }

    #[test]
    fn cells_are_categories_and_numbers() {
        let src = "@chart(\"s.csv\", x=\"m\")\n@bar(\"v\")\n@line(\"w\")\n@end(chart)\n";
        assert_eq!(
            located(src, "m,v,w\na,1,x\n,2,1e400\n"),
            [
                ("\"m\"".into(), "row 3 of `s.csv` has no `m`".into()),
                ("\"w\"".into(), "row 2 of `s.csv` has `x` in `w`, which isn't a number".into()),
            ]
        );
        assert_eq!(
            lowered(src, "m,v,w\na,1,2\nb,2,-1e400\n").unwrap_err(),
            ["row 3 of `s.csv` has `-1e400` in `w`, too large a number"]
        );
        let long = "1".repeat(30) + " ";
        assert_eq!(
            lowered(src, &format!("m,v,w\na,1,{long}\n")).unwrap_err(),
            [format!("row 2 of `s.csv` has `{}…` in `w`, which isn't a number", "1".repeat(24))]
        );
    }

    #[test]
    fn a_series_with_no_values_is_an_error() {
        let src = "@chart(\"s.csv\", x=\"m\")\n@bar(\"v\")\n@line(\"w\")\n@end(chart)\n";
        assert_eq!(
            located(src, "m,v,w\na,,\nb,,\n"),
            [
                ("\"v\"".into(), "`v` has no values in `s.csv`".into()),
                ("\"w\"".into(), "`w` has no values in `s.csv`".into()),
            ]
        );
    }

    #[test]
    fn a_pies_values_are_zero_or_more_and_add_up_to_more() {
        let src = "@chart(\"b.csv\", category=\"t\")\n@pie(\"v\")\n@end(chart)\n";
        assert_eq!(lowered(src, "t,v\na,1\nb,\n").unwrap_err(), ["row 3 of `b.csv` has no `v`"]);
        assert_eq!(lowered(src, "t,v\na,1\nb,-2\n").unwrap_err(), ["row 3 of `b.csv` has `-2` in `v`, below 0"]);
        assert_eq!(lowered(src, "t,v\na,0\nb,0e5\n").unwrap_err(), ["`v` adds up to 0 in `b.csv`"]);
        assert!(lowered(src, "t,v\na,0\nb,1e-400\nc,5e-324\n").is_ok(), "a subnormal is above 0");
    }

    #[test]
    fn limits_name_themselves() {
        let pie = "@chart(\"b.csv\", category=\"t\")\n@pie(\"v\")\n@end(chart)\n";
        let rows = |n: usize| format!("t,v\n{}", (0..n).map(|i| format!("r{i},1\n")).collect::<String>());
        assert!(lowered(pie, &rows(MAX_LEGEND)).is_ok());
        assert_eq!(
            lowered(pie, &rows(MAX_LEGEND + 1)).unwrap_err(),
            ["`b.csv` has 65 rows, and a pie lists at most 64 categories"]
        );
        let bars = "@chart(\"s.csv\", x=\"t\")\n@bar(\"v\")\n@line(\"v\")\n@bar(\"w\")\n@end(chart)\n";
        let rows = |n: usize| format!("t,v,w\n{}", (0..n).map(|i| format!("r{i},1,2\n")).collect::<String>());
        assert!(lowered(bars, &rows(MAX_MARKS / 3)).is_ok());
        assert_eq!(
            lowered(bars, &rows(MAX_MARKS / 3 + 1)).unwrap_err(),
            ["`s.csv` has 6,667 rows: the chart would draw 20,001 marks, and it draws at most 20,000"]
        );
    }

    #[test]
    fn a_chart_request_is_drawn_from_its_file() {
        use crate::export::ChartRequest;
        let open = |path: &str, _| if path == "s.csv" { Ok(SALES.into()) } else { Err(Unread::Missing) };
        let read = Snapshot::read(["s.csv", "t.csv"], &Snapshot::default(), 1, open, || true).unwrap();
        let svg =
            |request: &ChartRequest| draw(request, |path| read.get(path).cloned(), None).expect("its file is held");
        let request = |source: &str| ChartRequest {
            context: crate::session::ResourceContext::new(None),
            font: None,
            paper: pdf::Paper::A4,
            em: 11.0,
            source: source.to_owned(),
        };
        let chart = "@chart(\"s.csv\", x=\"month\", caption=@format(See @ref(fig-x).)) {#fig-s}\n@bar(\"revenue\")\n@end(chart)\n";
        let Drawing { html: drawn, warnings, .. } = svg(&request(chart)).unwrap();
        assert!(warnings.is_empty());
        assert!(drawn.starts_with("<svg ") && drawn.contains("fill=\"#2a7fe0\""), "{drawn}");
        let gone = "@chart(\"t.csv\", x=\"month\")\n@bar(\"revenue\")\n@end(chart)\n";
        let errors = svg(&request(gone)).unwrap_err();
        assert_eq!(
            errors.iter().map(|d| (&gone[d.span.clone()], d.message.as_str())).collect::<Vec<_>>(),
            [("\"t.csv\"", "can't read the file `t.csv`")]
        );
        // Not a chart, a chart with errors or a file not its own: nothing to draw or say.
        for source in [
            "# Hi\n",
            "@chart(\"s.csv\")\n@bar(\"revenue\")\n@end(chart)\n",
            "@chart(\"../s.csv\", x=\"month\")\n@bar(\"revenue\")\n@end(chart)\n",
        ] {
            assert_eq!(svg(&request(source)), Err(Vec::new()), "{source}");
        }
        // A file that isn't held says nothing: another version is coming.
        let other = "@chart(\"u.csv\", x=\"month\")\n@bar(\"revenue\")\n@end(chart)\n";
        assert_eq!(super::draw(&request(other), |path| read.get(path).cloned(), None), None);
        // A table's rows, and what is wrong with its file.
        let table = "@table(\"s.csv\", columns=[\"costs\", \"month\"], align=[right, left], caption=\"C\") {#t}";
        let Drawing { html: drawn, .. } = svg(&request(table)).unwrap();
        let row = "<td data-cell=\"1,0\" style=\"text-align:right\">4</td>\
                   <td data-cell=\"1,1\" style=\"text-align:left\">Jan</td></tr>";
        assert!(drawn.starts_with("<span class=\"scroll\"><table><thead>") && drawn.contains(row), "{drawn}");
        assert_eq!(svg(&request("@table(\"t.csv\")")).unwrap_err()[0].message, "can't read the file `t.csv`");
        for source in ["@table()\n@header(a)\n@end(table)", "@table(\"../s.csv\")"] {
            assert_eq!(svg(&request(source)), Err(Vec::new()), "{source}");
        }
        // The names of the columns drawn, in their order.
        assert_eq!(svg(&request(table)).unwrap().columns, ["costs", "month"]);
        assert_eq!(svg(&request("@table(\"s.csv\")")).unwrap().columns[0], "month");
        assert!(svg(&request(chart)).unwrap().columns.is_empty());
        // A plot reads no file, and says what sampling found.
        let plot = "@plot(xmin=-1, xmax=1)\nf(x) = x\ng(x) = @ln(-1 - x^2)\n@end(plot)\n";
        let Drawing { html: drawn, warnings, .. } = svg(&request(plot)).unwrap();
        assert!(drawn.starts_with("<svg ") && drawn.contains("stroke=\"#2a7fe0\""), "{drawn}");
        let said: Vec<_> = warnings.iter().map(|d| (&plot[d.span.clone()], d.message.as_str())).collect();
        assert_eq!(said, [("g", "no sampled x between -1 and 1 gives `g` a real value")]);
        let wrong = "@plot(xmin=-1, xmax=1)\nf(x) = y\n@end(plot)\n";
        assert_eq!(svg(&request(wrong)), Err(Vec::new()));
    }

    #[test]
    fn a_chart_with_errors_in_its_source_isnt_lowered() {
        for src in [
            "@chart(\"s.csv\")\n@bar(\"v\")\n@end(chart)\n",
            "@chart(\"s.csv\", x=\"m\")\n@end(chart)\n",
            "@chart(\"s.csv\", x=\"m\")\n@pie(\"v\")\n@end(chart)\n",
            "@chart(\"s.csv\", category=\"m\")\n@pie(\"v\")\n@pie(\"w\")\n@end(chart)\n",
            "@chart(\"s.csv\", x=\"m\")\n@bar()\n@end(chart)\n",
            "@chart(\"s.csv\", x=\"m\")\n@scatter(\"v\")\n@bar(\"w\")\n@end(chart)\n",
            "@chart(\"s.csv\", x=\"m\")\n@line(\"v\")\n@scatter(\"w\")\n@end(chart)\n",
            "@chart(\"s.csv\", category=\"m\")\n@scatter(\"v\")\n@end(chart)\n",
        ] {
            assert_eq!(lowered(src, "garbage\""), Err(Vec::new()), "{src}");
        }
    }
}
