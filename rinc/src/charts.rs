//! Charts, the first command block: `@chart("data.csv", x="month", …)
//! {#label}`, a series a line (`@bar(…)`, `@line(…)`, `@scatter(…)`,
//! `@pie(…)`), then `@end(chart)`. What its arguments and series hold, and how they
//! combine; the data itself is read where files are.

use crate::Diagnostic;
use crate::ast::{Arg, Axis, Chart, Quoted, Series, SeriesKind, Span, ValueKind};
use crate::block::{Body, Opener};
use crate::color::Color;
use crate::commands::{body_command, line_command};
use crate::scope::ScopeKind;

/// What a chart takes after its path, each with how it is written.
pub const KEYS: &[(&str, &str)] = &[
    ("x", "x=\"column\": along the x axis, the categories of bars and lines or the numbers of points"),
    ("category", "category=\"column\": the names of a pie's slices"),
    ("caption", "caption=\"…\", or caption=@format(…) for text with markup"),
    ("xlabel", "xlabel=\"…\": the x axis' title"),
    ("ylabel", "ylabel=\"…\": the y axis' title"),
    ("width", "width=\"60%\": a number and a unit"),
    ("height", "height=\"5cm\": a number and a unit"),
];

/// What a bar, a line or points take after their column, each with how it
/// is written; a pie takes nothing more.
pub const SERIES_KEYS: &[(&str, &str)] = &[
    ("label", "label=\"…\": the series' name in the legend"),
    ("color", "color=\"teal\": a color name, #rrggbb or #rrggbbaa"),
];

/// The keys a series of `kind` takes after its column.
pub fn series_keys(kind: SeriesKind) -> &'static [(&'static str, &'static str)] {
    match kind {
        SeriesKind::Bar | SeriesKind::Line | SeriesKind::Scatter => SERIES_KEYS,
        SeriesKind::Pie => &[],
    }
}

/// How a chart is written, for help.
const USAGE: &str = "write `@chart(\"data.csv\", x=\"column\")`, the path from the document to the file in quotes";

/// How a chart's body is written, for help.
const BODY: &str = "write a series a line, `@bar(\"column\")`, `@line(\"column\")`, `@scatter(\"column\")` \
                    or `@pie(\"column\")`, and end the chart with `@end(chart)`";

/// Why points and bars or lines aren't drawn together, for help.
const MIXED: &str = "points stand at the numbers in `x`, and bars and lines at its categories: \
                     draw them in charts of their own";

/// The series a chart's body holds, read a line at a time: blank lines,
/// and `@bar(…)`, `@line(…)`, `@scatter(…)` or `@pie(…)` each on lines of
/// its own.
/// Anything else is an error, and opens nothing.
pub(crate) fn body(b: &mut Body<'_, '_>) -> Vec<Series> {
    let src = b.src();
    let mut series = Vec::new();
    while let Some(line) = b.line() {
        let text = &src[line.clone()];
        if text.trim().is_empty() {
            continue;
        }
        let Some(command) = body_command(text, "chart") else {
            let shown = line.start + text.len() - text.trim_start().len()..line.start + text.trim_end().len();
            let d = match line_command(text).filter(|c| c.name == "end") {
                Some(_) => Diagnostic::error(shown, format!("`{}` doesn't close this `@chart(…)`", text.trim_end()))
                    .help("end the chart with `@end(chart)`"),
                None => Diagnostic::error(shown, "a chart holds its series, one a line").help(BODY),
            };
            b.out.report(d);
            continue;
        };
        let opening = line.start..line.start + 1 + command.name.len() + 1;
        let open = opening.end - 1;
        let kind = SeriesKind::from_name(command.name).expect("a series command names a kind of series");
        let mark = b.out.mark();
        let parsed = crate::args::read_in(src, open, &b.open_blocks(), b.out);
        let Some(end) = parsed.end else {
            // It runs to the chart's end. What it holds isn't checked.
            b.out.forget_diagnostics(mark);
            b.out.scope(ScopeKind::Series, opening.clone(), open + 1..parsed.stop, None);
            let d = Diagnostic::error(opening, format!("`@{}(` isn't closed", command.name)).help("end it with `)`");
            b.out.report(d);
            let args = parsed.groups.into_iter().flatten().take(1);
            series.push(one(kind, args, line.start..parsed.stop, &mut Vec::new()));
            b.resume_after(parsed.stop);
            continue;
        };
        b.out.scope(ScopeKind::Series, opening.clone(), open + 1..end - 1, Some(end - 1..end));
        let line_end = src[end..].find('\n').map_or(src.len(), |n| end + n);
        let after = src[end..line_end].trim();
        if !after.is_empty() {
            let at = end + src[end..line_end].find(after).unwrap_or(0);
            let d = Diagnostic::error(
                at..at + after.len(),
                format!("nothing may follow `@{}(…)` on its line", command.name),
            );
            b.out.report(d.help("put a series on a line of its own"));
        }
        let mut diagnostics = Vec::new();
        series.push(one(kind, parsed.groups.into_iter().flatten(), line.start..end, &mut diagnostics));
        diagnostics.into_iter().for_each(|d| b.out.report(d));
        b.resume_after(end);
    }
    series
}

/// The series of `kind` that `args` describe, written over `span`, its
/// column empty when it names none. What is wrong with them goes to
/// `out`.
fn one(kind: SeriesKind, args: impl IntoIterator<Item = Arg>, span: Span, out: &mut Vec<Diagnostic>) -> Series {
    let name = kind.name();
    let mut args = args.into_iter().peekable();
    let column = match args.next_if(|a| a.key.is_none() && matches!(a.value.kind, ValueKind::Str(_))) {
        Some(arg) => named(arg, &format!("`@{name}(…)` names a column"), out),
        None => {
            let at = args.peek().map_or(span.start..span.start + 2 + name.len(), |a| a.span.clone());
            let d = Diagnostic::error(at, format!("a series starts with its column: `@{name}(\"column\")`"));
            out.push(d.help("write the column's name, as the file's first row has it, in quotes"));
            None
        }
    };
    let column = column.unwrap_or(Quoted { value: String::new(), span: span.start..span.start });
    let mut series = Series { kind, column, label: None, color: None, span };
    let mut set: Vec<String> = Vec::new();
    for arg in args {
        let Some(key) = arg.key.clone() else {
            out.push(Diagnostic::error(arg.span, "after its column, a series takes `key=value`").help(BODY));
            continue;
        };
        let series_key = SERIES_KEYS.iter().any(|(k, _)| *k == key);
        if series_key && !series_keys(kind).iter().any(|(k, _)| *k == key) {
            let d = Diagnostic::error(arg.span, format!("a pie takes no `{key}`"));
            out.push(d.help("a pie's colors and legend are its categories"));
            continue;
        }
        if !series_key {
            let d = Diagnostic::error(arg.span, format!("a series has no `{key}`"));
            let takes =
                if kind == SeriesKind::Pie { "a pie takes only its column" } else { "it takes `label` and `color`" };
            out.push(d.help(takes));
            continue;
        }
        if set.contains(&key) {
            out.push(Diagnostic::error(arg.span, format!("`{key}` is set twice")).help("set each once"));
            continue;
        }
        set.push(key.clone());
        if key == "label" {
            series.label = named(arg, "a label holds text", out);
        } else {
            series.color = color(arg, out);
        }
    }
    series
}

/// The non-empty string `arg` holds; else `empty`, or that it isn't one,
/// goes to `out`.
pub(crate) fn named(arg: Arg, empty: &str, out: &mut Vec<Diagnostic>) -> Option<Quoted> {
    let what = arg.key.as_deref().map_or("this".to_owned(), |k| format!("`{k}`"));
    match arg.value.kind {
        ValueKind::Str(value) if value.trim().is_empty() => {
            out.push(Diagnostic::error(arg.value.span, empty).help("write it in the quotes"));
            None
        }
        ValueKind::Str(value) => Some(Quoted { value, span: arg.value.span }),
        _ => {
            out.push(Diagnostic::error(arg.value.span, format!("{what} is a string")).help("write it in quotes"));
            None
        }
    }
}

/// The color `arg` holds, a string as `{…}` takes one; else what is wrong
/// goes to `out`.
fn color(arg: Arg, out: &mut Vec<Diagnostic>) -> Option<(Color, Span)> {
    let span = arg.value.span.clone();
    let written = named(arg, "a color is named", out)?;
    match Color::parse(&written.value) {
        Some(c) => Some((c, span)),
        None => {
            let d = Diagnostic::error(span, format!("`{}` isn't a color", written.value));
            out.push(d.help("write a color name in lower case, `#rrggbb` or `#rrggbbaa`"));
            None
        }
    }
}

/// The chart its `opener` and `series` describe; what is wrong goes to
/// `out`. How its arguments and series combine is checked only when
/// `closed`: what an unclosed body holds isn't checked.
pub(crate) fn chart(opener: Opener, series: Vec<Series>, closed: bool, out: &mut Vec<Diagnostic>) -> Chart {
    let Opener { args, opening, label } = opener;
    let mut args = args.into_iter().peekable();
    let (path, path_span) = match args.next_if(|a| a.key.is_none() && matches!(a.value.kind, ValueKind::Str(_))) {
        Some(Arg { value, .. }) => {
            let ValueKind::Str(path) = value.kind else { unreachable!() };
            if path.trim().is_empty() {
                out.push(Diagnostic::error(value.span.clone(), "a chart's path names its data file").help(USAGE));
            }
            (path, value.span)
        }
        None => {
            let at = args.peek().map_or(opening.clone(), |a| a.span.clone());
            out.push(Diagnostic::error(at, "a chart starts with its data file's path").help(USAGE));
            (String::new(), opening.end..opening.end)
        }
    };
    let mut chart = Chart {
        path,
        path_span,
        axis: None,
        caption: None,
        xlabel: None,
        ylabel: None,
        width: None,
        height: None,
        label,
        series,
    };
    let mut axes: Vec<(Axis, Span)> = Vec::new();
    let mut labels: Vec<Span> = Vec::new();
    let mut set: Vec<String> = Vec::new();
    for arg in args {
        let Some(key) = arg.key.clone() else {
            out.push(Diagnostic::error(arg.span, "after its path, a chart takes `key=value`").help(USAGE));
            continue;
        };
        if !KEYS.iter().any(|(k, _)| *k == key) {
            let keys: Vec<String> = KEYS.iter().map(|(k, _)| format!("`{k}`")).collect();
            let d = Diagnostic::error(arg.span, format!("a chart has no `{key}`"));
            out.push(d.help(format!("it takes {}", keys.join(", "))));
            continue;
        }
        if set.contains(&key) {
            out.push(Diagnostic::error(arg.span, format!("`{key}` is set twice")).help("set each once"));
            continue;
        }
        set.push(key.clone());
        let span = arg.span.clone();
        match key.as_str() {
            "x" => axes.extend(named(arg, "`x` names a column", out).map(|c| (Axis::X(c), span))),
            "category" => axes.extend(named(arg, "`category` names a column", out).map(|c| (Axis::Category(c), span))),
            "caption" => chart.caption = crate::figures::caption(arg.value, out),
            "xlabel" => {
                labels.push(span);
                chart.xlabel = named(arg, "an axis' title holds text", out);
            }
            "ylabel" => {
                labels.push(span);
                chart.ylabel = named(arg, "an axis' title holds text", out);
            }
            "width" => chart.width = crate::figures::size(&key, arg.value, out),
            _ => chart.height = crate::figures::size(&key, arg.value, out),
        }
    }
    if axes.len() == 1 {
        chart.axis = axes.pop().map(|(axis, _)| axis);
    }
    if closed {
        let named = set.iter().any(|k| k == "x" || k == "category");
        combinations(&chart, &axes, named, &labels, &opening, out);
    }
    chart
}

/// What is wrong with how `chart`'s arguments and series combine: the
/// `axes` it names (when more than one, so none is its axis), whether it
/// gives `x` or `category` at all (`named`, maybe wrongly), and where it
/// gives an axis' title, `labels`. Its `@chart(` is at `opening`.
fn combinations(
    chart: &Chart,
    axes: &[(Axis, Span)],
    named: bool,
    labels: &[Span],
    opening: &Span,
    out: &mut Vec<Diagnostic>,
) {
    let name = opening.start..opening.end - 1;
    if let [_, (_, second), ..] = axes {
        let d = Diagnostic::error(second.clone(), "a chart has `x` or `category`, not both");
        out.push(d.help("write `x=\"column\"` for bars and lines, or `category=\"column\"` for a pie"));
    }
    let pie = matches!(chart.axis, Some(Axis::Category(_)));
    if !named {
        let d = Diagnostic::error(name.clone(), "a chart names the column of its categories");
        out.push(d.help("write `x=\"column\"` for bars, lines and points, or `category=\"column\"` for a pie"));
    }
    if pie {
        for at in labels {
            out.push(Diagnostic::error(at.clone(), "a pie has no axes").help("leave `xlabel` and `ylabel` out"));
        }
    }
    if chart.series.is_empty() {
        out.push(Diagnostic::error(name, "a chart draws at least one series").help(BODY));
    }
    let mut pies = 0;
    let mut drawn = std::collections::HashSet::new();
    // Whether the chart stands at numbers along x, or at categories: as
    // its first bar, line or points do.
    let numbers = chart.series.iter().find(|s| s.kind != SeriesKind::Pie).map(|s| s.kind == SeriesKind::Scatter);
    for s in &chart.series {
        let at = s.span.start..s.span.start + 1 + s.kind.name().len();
        match (s.kind, &chart.axis) {
            (SeriesKind::Pie, Some(Axis::X(_))) => {
                let d = Diagnostic::error(at.clone(), "a pie chart names its slices with `category=`");
                out.push(d.help("write `category=\"column\"` in place of `x`"));
            }
            (SeriesKind::Bar | SeriesKind::Line | SeriesKind::Scatter, Some(Axis::Category(_))) => {
                let d = Diagnostic::error(at.clone(), "bars, lines and points go along `x=`");
                out.push(d.help("write `x=\"column\"` in place of `category`, or draw a `@pie(…)`"));
            }
            (SeriesKind::Bar | SeriesKind::Line, _) if numbers == Some(true) => {
                let d = Diagnostic::error(at.clone(), format!("`@{}(…)` doesn't go with points", s.kind.name()));
                out.push(d.help(MIXED));
            }
            (SeriesKind::Scatter, _) if numbers == Some(false) => {
                let d = Diagnostic::error(at.clone(), "`@scatter(…)` doesn't go with bars or lines");
                out.push(d.help(MIXED));
            }
            _ => {}
        }
        if s.kind == SeriesKind::Pie {
            pies += 1;
            if pies == 2 {
                out.push(Diagnostic::error(at.clone(), "a pie chart has one series").help("draw one `@pie(…)`"));
            }
        }
        if !s.column.value.is_empty() && !drawn.insert((s.kind, s.column.value.as_str())) {
            let d = Diagnostic::error(at, format!("`@{}(\"{}\")` is drawn already", s.kind.name(), s.column.value));
            out.push(d.help("draw each series once"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::BlockKind;
    use crate::scope::ScopeKind;

    /// The chart `src` starts with, and its diagnostics' messages.
    fn read(src: &str) -> (Chart, Vec<String>) {
        let a = crate::analyze(src);
        crate::scope::check(src, a.scopes()).unwrap_or_else(|i| panic!("scope {i}: {:?}", a.scopes()));
        let BlockKind::Chart(chart) = &a.document().blocks[0].kind else { panic!("{:?}", a.document().blocks) };
        (chart.clone(), a.diagnostics().iter().map(|d| d.message.clone()).collect())
    }

    fn errors(src: &str) -> Vec<String> {
        read(src).1
    }

    const BARS: &str = "@chart(\"sales.csv\", x=\"month\", caption=\"Sales\",\n       xlabel=\"Month\", ylabel=\"EUR\") {#fig-sales}\n@bar(\"revenue\")\n\n@bar(\"expenses\", label=\"Costs\", color=\"red\")\n@line(\"profit\")\n@end(chart)\n";

    #[test]
    fn a_chart_is_its_arguments_and_its_series() {
        let (chart, errors) = read(BARS);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(chart.path, "sales.csv");
        assert_eq!(&BARS[chart.path_span.clone()], "\"sales.csv\"");
        assert_eq!(chart.axis.as_ref().map(|a| a.column().value.as_str()), Some("month"));
        assert!(matches!(chart.axis, Some(Axis::X(_))));
        assert_eq!(chart.caption.as_ref().map(|c| c.plain_text()).as_deref(), Some("Sales"));
        assert_eq!(chart.xlabel.as_ref().map(|q| q.value.as_str()), Some("Month"));
        assert_eq!(chart.ylabel.as_ref().map(|q| q.value.as_str()), Some("EUR"));
        assert_eq!(chart.label.as_deref(), Some("fig-sales"));
        let series: Vec<_> = chart.series.iter().map(|s| (s.kind, s.column.value.as_str())).collect();
        assert_eq!(series, [(SeriesKind::Bar, "revenue"), (SeriesKind::Bar, "expenses"), (SeriesKind::Line, "profit")]);
        let costs = &chart.series[1];
        assert_eq!(costs.label.as_ref().map(|q| q.value.as_str()), Some("Costs"));
        assert_eq!(costs.color.as_ref().map(|c| c.0), Some(Color::rgb(255, 0, 0)));
        assert_eq!(&BARS[costs.span.clone()], "@bar(\"expenses\", label=\"Costs\", color=\"red\")");
    }

    #[test]
    fn a_pie_names_its_slices_with_category() {
        let (chart, errors) = read("@chart(\"e.csv\", category=\"dept\")\n@pie(\"amount\")\n@end(chart)");
        assert!(errors.is_empty(), "{errors:?}");
        assert!(matches!(chart.axis, Some(Axis::Category(_))));
        assert_eq!(chart.series.len(), 1);
    }

    #[test]
    fn points_are_series_along_x_with_a_label_and_a_color() {
        let src = "@chart(\"b.csv\", x=\"size\", xlabel=\"Size\", ylabel=\"ms\")\n\
                   @scatter(\"fast\")\n@scatter(\"slow\", label=\"Slow\", color=\"#aa0000\")\n@end(chart)";
        let (chart, errors) = read(src);
        assert!(errors.is_empty(), "{errors:?}");
        assert!(matches!(&chart.axis, Some(Axis::X(c)) if c.value == "size"));
        let series: Vec<_> = chart.series.iter().map(|s| (s.kind, s.column.value.as_str())).collect();
        assert_eq!(series, [(SeriesKind::Scatter, "fast"), (SeriesKind::Scatter, "slow")]);
        assert_eq!(chart.series[1].label.as_ref().map(|q| q.value.as_str()), Some("Slow"));
        assert_eq!(chart.series[1].color.as_ref().map(|c| c.0), Some(Color::rgb(0xaa, 0, 0)));
        assert_eq!(series_keys(SeriesKind::Scatter), SERIES_KEYS);
    }

    #[test]
    fn points_and_bars_or_lines_are_charted_apart() {
        let chart = |series: &str| errors(&format!("@chart(\"a.csv\", x=\"m\")\n{series}\n@end(chart)"));
        let at = |series: &str| {
            let src = format!("@chart(\"a.csv\", x=\"m\")\n{series}\n@end(chart)");
            let a = crate::analyze(src.as_str());
            a.diagnostics().iter().map(|d| src[d.span.clone()].to_owned()).collect::<Vec<_>>()
        };
        // The first of them says which the chart is.
        assert_eq!(chart("@scatter(\"v\")\n@bar(\"w\")"), ["`@bar(…)` doesn't go with points"]);
        assert_eq!(chart("@scatter(\"v\")\n@line(\"w\")"), ["`@line(…)` doesn't go with points"]);
        assert_eq!(chart("@line(\"v\")\n@scatter(\"w\")"), ["`@scatter(…)` doesn't go with bars or lines"]);
        assert_eq!(at("@bar(\"v\")\n@scatter(\"w\")\n@scatter(\"z\")"), ["@scatter", "@scatter"]);
        assert_eq!(chart("@scatter(\"v\")\n@scatter(\"v\")"), ["`@scatter(\"v\")` is drawn already"]);
        assert_eq!(chart("@scatter(\"v\")\n@pie(\"w\")"), ["a pie chart names its slices with `category=`"]);
        assert!(chart("@scatter(\"v\")\n\n@scatter(\"w\")").is_empty());
    }

    #[test]
    fn the_block_spans_its_opener_to_its_closer_and_its_scopes_say_so() {
        let src = "Before\n\n@chart(\"a.csv\", x=\"m\")\n@bar(\"v\")\n@end(chart)\nAfter";
        let a = crate::analyze(src);
        let kinds: Vec<_> = a.document().blocks.iter().map(|b| &src[b.span.clone()]).collect();
        assert_eq!(kinds, ["Before", "@chart(\"a.csv\", x=\"m\")\n@bar(\"v\")\n@end(chart)", "After"]);
        let scopes: Vec<_> = a.scopes().iter().map(|s| (s.kind, &src[s.content.clone()])).collect();
        assert!(scopes.contains(&(ScopeKind::BlockArguments, "\"a.csv\", x=\"m\"")), "{scopes:?}");
        assert!(scopes.contains(&(ScopeKind::Chart, "@bar(\"v\")")), "{scopes:?}");
        assert!(scopes.contains(&(ScopeKind::Series, "\"v\"")), "{scopes:?}");
        let chart = a.scopes().iter().find(|s| s.kind == ScopeKind::Chart).unwrap();
        assert_eq!(&src[chart.open.clone()], "@chart");
        assert_eq!(chart.close.clone().map(|c| &src[c]), Some("@end(chart)"));
        // In the body, and in the opener's arguments.
        assert_eq!(a.scopes()[a.scope_at(src.find("@bar").unwrap())].kind, ScopeKind::Chart);
        assert_eq!(a.scopes()[a.scope_at(src.find("x=").unwrap())].kind, ScopeKind::BlockArguments);
    }

    #[test]
    fn its_arguments_and_series_may_take_lines() {
        let src = "@chart(\"a.csv\",\n  x=\"m\") {#c}\n@bar(\"v\",\n  label=\"V\")\n@end(chart)";
        let (chart, errors) = read(src);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(chart.series[0].label.as_ref().map(|q| q.value.as_str()), Some("V"));
    }

    #[test]
    fn what_follows_the_closer_is_an_error_and_the_chart_is_closed() {
        let src = "@chart(\"a.csv\", x=\"m\")\n@bar(\"v\")\n@end(chart) x\nAfter";
        let a = crate::analyze(src);
        let messages: Vec<_> = a.diagnostics().iter().map(|d| (d.message.as_str(), &src[d.span.clone()])).collect();
        assert_eq!(messages, [("nothing may follow `@end(chart)` on its line", "x")]);
        assert_eq!(a.document().blocks.len(), 2, "{:?}", a.document().blocks);
        // Spaces are fine.
        assert!(errors("@chart(\"a.csv\", x=\"m\")\n@bar(\"v\")\n@end(chart)   ").is_empty());
    }

    #[test]
    fn only_its_own_end_closes_a_chart() {
        for closer in ["@end(charts)", "@end(chart", "@end(plot)", " @end(chart)"] {
            let src = format!("@chart(\"a.csv\", x=\"m\")\n@bar(\"v\")\n{closer}\nAfter");
            let a = crate::analyze(src.as_str());
            assert_eq!(a.document().blocks.len(), 1, "{closer}: {:?}", a.document().blocks);
            let messages: Vec<_> = a.diagnostics().iter().map(|d| d.message.as_str()).collect();
            // What the unclosed body holds isn't checked.
            assert_eq!(messages, ["`@chart(…)` isn't closed"], "{closer}");
        }
        // Closed later, the wrong closer is the body's error.
        let src = "@chart(\"a.csv\", x=\"m\")\n@bar(\"v\")\n@end(plot)\n@end(chart)";
        assert_eq!(errors(src), ["`@end(plot)` doesn't close this `@chart(…)`"]);
    }

    #[test]
    fn a_body_holds_series_only_and_opens_nothing() {
        let src = "@chart(\"a.csv\", x=\"m\")\n@bar(\"v\")\n@end(callout)\n@code()\n@chart(\"b.csv\", x=\"m\")\n\
                   Text\n@end(chart)";
        let a = crate::analyze(src);
        let blocks = &a.document().blocks;
        assert!(matches!(blocks[..], [crate::ast::Block { kind: BlockKind::Chart(_), .. }]), "{blocks:?}");
        let messages: Vec<_> = a.diagnostics().iter().map(|d| (d.message.as_str(), &src[d.span.clone()])).collect();
        let stray = "a chart holds its series, one a line";
        let closer = "`@end(callout)` doesn't close this `@chart(…)`";
        assert_eq!(
            messages,
            [(closer, "@end(callout)"), (stray, "@code()"), (stray, "@chart(\"b.csv\", x=\"m\")"), (stray, "Text")]
        );
        crate::scope::check(src, a.scopes()).unwrap();
    }

    #[test]
    fn an_unclosed_series_runs_to_the_charts_end() {
        let src = "@chart(\"a.csv\", x=\"m\")\n@bar(\"v\",\n@line(\"w\")\n";
        let a = crate::analyze(src);
        let messages: Vec<_> = a.diagnostics().iter().map(|d| d.message.as_str()).collect();
        assert_eq!(messages, ["`@chart(…)` isn't closed"]);
        assert_eq!(a.scopes()[a.scope_at(src.len())].kind, ScopeKind::Series);
        let closed = format!("{src}@end(chart)\nAfter");
        let a = crate::analyze(closed.as_str());
        assert_eq!(a.document().blocks.len(), 2);
        let messages: Vec<_> = a.diagnostics().iter().map(|d| d.message.as_str()).collect();
        assert_eq!(messages, ["`@bar(` isn't closed"]);
        crate::scope::check(&closed, a.scopes()).unwrap();
        assert_eq!(a.scopes()[a.scope_at(closed.find("@line").unwrap())].kind, ScopeKind::Series);
    }

    #[test]
    fn unclosed_arguments_run_to_the_end_unchecked() {
        // Nothing after its path is checked, nor referred to.
        let src = "@chart(\"a.csv\", caption=@format(See @ref(nothing)), nope=1,\n@bar(\"v\")\n";
        let a = crate::analyze(src);
        let messages: Vec<_> = a.diagnostics().iter().map(|d| d.message.as_str()).collect();
        assert_eq!(messages, ["`@chart(` isn't closed"]);
        let BlockKind::Chart(chart) = &a.document().blocks[0].kind else { panic!() };
        assert_eq!(chart.path, "a.csv");
        assert!(chart.series.is_empty());
        crate::scope::check(src, a.scopes()).unwrap();
        assert_eq!(a.scopes()[a.scope_at(src.len())].kind, ScopeKind::BlockArguments);
        // Without its path, nothing is kept.
        let src = "@chart(caption=@format(See @ref(nothing)),\n";
        let messages: Vec<_> = crate::analyze(src).diagnostics().iter().map(|d| d.message.clone()).collect();
        assert_eq!(messages, ["`@chart(` isn't closed"]);
    }

    #[test]
    fn a_stray_end_closes_nothing() {
        let a = crate::analyze("Text\n@end(chart)\nMore");
        let messages: Vec<_> = a.diagnostics().iter().map(|d| d.message.as_str()).collect();
        assert_eq!(messages, ["`@end(chart)` closes nothing"]);
        assert_eq!(a.document().blocks.len(), 2, "{:?}", a.document().blocks);
    }

    #[test]
    fn series_belong_in_a_chart() {
        let errors =
            |src: &str| crate::analyze(src).diagnostics().iter().map(|d| d.message.clone()).collect::<Vec<_>>();
        assert_eq!(errors("See @bar(\"x\")."), ["`@bar(…)` goes in a chart"]);
        assert_eq!(errors("@bar(\"x\")"), ["`@bar(…)` goes in a chart"]);
        assert_eq!(errors("@scatter(\"x\")"), ["`@scatter(…)` goes in a chart"]);
        assert_eq!(errors("See @chart(\"a.csv\")."), ["`@chart(…)` is a block of its own"]);
    }

    #[test]
    fn arguments_are_checked() {
        let chart = |args: &str, series: &str| errors(&format!("@chart({args})\n{series}\n@end(chart)"));
        assert_eq!(chart("x=\"m\"", "@bar(\"v\")"), ["a chart starts with its data file's path"]);
        assert_eq!(chart("\"\", x=\"m\"", "@bar(\"v\")"), ["a chart's path names its data file"]);
        assert_eq!(chart("\"a.csv\", x=\"m\", nope=\"1\"", "@bar(\"v\")"), ["a chart has no `nope`"]);
        assert_eq!(chart("\"a.csv\", x=\"m\", x=\"n\"", "@bar(\"v\")"), ["`x` is set twice"]);
        assert_eq!(chart("\"a.csv\", x=\"\"", "@bar(\"v\")"), ["`x` names a column"]);
        assert_eq!(chart("\"a.csv\", x=m", "@bar(\"v\")"), ["`x` is a string"]);
        assert_eq!(chart("\"a.csv\", x=\"m\", caption=\" \"", "@bar(\"v\")"), ["a caption holds text"]);
        assert_eq!(chart("\"a.csv\", x=\"m\", xlabel=\"\"", "@bar(\"v\")"), ["an axis' title holds text"]);
        assert_eq!(chart("\"a.csv\", x=\"m\", width=5", "@bar(\"v\")"), ["`width` is a string"]);
        assert_eq!(chart("\"a.csv\", x=\"m\"", "@bar()"), ["a series starts with its column: `@bar(\"column\")`"]);
        assert_eq!(chart("\"a.csv\", x=\"m\"", "@bar(\"\")"), ["`@bar(…)` names a column"]);
        assert_eq!(chart("\"a.csv\", x=\"m\"", "@bar(\"v\", nope=\"1\")"), ["a series has no `nope`"]);
        assert_eq!(chart("\"a.csv\", x=\"m\"", "@bar(\"v\", color=\"teal2\")"), ["`teal2` isn't a color"]);
        assert_eq!(chart("\"a.csv\", x=\"m\"", "@bar(\"v\", label=\"\")"), ["a label holds text"]);
        assert_eq!(chart("\"a.csv\", x=\"m\"", "@bar(\"v\") x"), ["nothing may follow `@bar(…)` on its line"]);
        assert_eq!(chart("\"a.csv\", category=\"m\"", "@pie(\"v\", color=\"red\")"), ["a pie takes no `color`"]);
        assert_eq!(chart("\"a.csv\", category=\"m\"", "@pie(\"v\", label=\"V\")"), ["a pie takes no `label`"]);
        let (c, _) = read("@chart(\"a.csv\", x=\"m\")\n@bar(\"v\", color=\"#00000080\")\n@end(chart)");
        assert_eq!(c.series[0].color.as_ref().map(|c| c.0), Some(Color { r: 0, g: 0, b: 0, a: 128 }));
    }

    #[test]
    fn incompatible_combinations_are_errors() {
        let chart = |args: &str, series: &str| errors(&format!("@chart(\"a.csv\"{args})\n{series}\n@end(chart)"));
        assert_eq!(chart(", x=\"m\", category=\"c\"", "@bar(\"v\")"), ["a chart has `x` or `category`, not both"]);
        assert_eq!(chart("", "@bar(\"v\")"), ["a chart names the column of its categories"]);
        assert_eq!(chart(", x=\"m\"", "@pie(\"v\")"), ["a pie chart names its slices with `category=`"]);
        assert_eq!(chart(", category=\"m\"", "@bar(\"v\")"), ["bars, lines and points go along `x=`"]);
        assert_eq!(chart(", category=\"m\"", "@line(\"v\")"), ["bars, lines and points go along `x=`"]);
        assert_eq!(chart(", category=\"m\"", "@scatter(\"v\")"), ["bars, lines and points go along `x=`"]);
        assert_eq!(chart(", category=\"m\"", "@pie(\"v\")\n@pie(\"w\")"), ["a pie chart has one series"]);
        assert_eq!(chart(", category=\"m\", xlabel=\"X\"", "@pie(\"v\")"), ["a pie has no axes"]);
        assert_eq!(chart(", category=\"m\", ylabel=\"Y\"", "@pie(\"v\")"), ["a pie has no axes"]);
        assert_eq!(chart(", x=\"m\"", ""), ["a chart draws at least one series"]);
        assert_eq!(chart(", x=\"m\"", "@bar(\"v\")\n@bar(\"v\")"), ["`@bar(\"v\")` is drawn already"]);
        assert!(chart(", x=\"m\"", "@bar(\"v\")\n@line(\"v\")").is_empty());
    }
}
