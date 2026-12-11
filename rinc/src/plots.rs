//! Plots, a command block: `@plot(xmin=-5, xmax=5, …) {#label}`, a
//! function a line (`f(x) = x^2`), then `@end(plot)`.
//!
//! Each line is Rin math, read by the same parser as any formula, with the
//! names defined up to it declared functions: `g(x) = f(x) + 1` applies the
//! `f` above it. What a definition computes is checked by the evaluator
//! ([`crate::math::eval`]); drawing it is up to a backend.

use crate::Diagnostic;
use crate::ast::{Arg, Bound, Plot, PlotFunction, Span, ValueKind};
use crate::block::{Body, Opener};
use crate::commands::line_command;
use crate::math::ast::{Expr, ExprKind};
use crate::math::eval::Functions;
use crate::math::{self, Mode};

/// What a plot takes, each with how it is written.
pub const KEYS: &[(&str, &str)] = &[
    ("xmin", "xmin=-5: the least x drawn"),
    ("xmax", "xmax=5: the greatest x drawn"),
    ("ymin", "ymin=-1: the least y shown, with ymax; worked out without them"),
    ("ymax", "ymax=1: the greatest y shown, with ymin"),
    ("caption", "caption=\"…\", or caption=@format(…) for text with markup"),
    ("xlabel", "xlabel=\"…\": the x axis' title"),
    ("ylabel", "ylabel=\"…\": the y axis' title"),
    ("width", "width=\"60%\": a number and a unit"),
    ("height", "height=\"5cm\": a number and a unit"),
];

/// The most functions a plot draws.
pub const MAX_FUNCTIONS: usize = 16;

/// The fewest steps from one `f64` to the next a plot's range spans, end
/// to end: about `2⁻⁴⁰` of its ends' size, for normal numbers. Within it,
/// every tick, sample and label of an axis is distinct and exact.
pub const MIN_STEPS: u64 = 1 << 12;

/// How a plot is written, for help.
const USAGE: &str = "write `@plot(xmin=-5, xmax=5)`, the range of x it draws";

/// How a plot's body is written, for help.
const BODY: &str = "write a function a line, `f(x) = x^2`, and end the plot with `@end(plot)`";

/// Whether the range from `lo` to `hi` is one a plot draws: `lo` below
/// `hi`, at least [`MIN_STEPS`] steps from one `f64` to the next apart.
pub fn wide_enough(lo: f64, hi: f64) -> bool {
    lo < hi && i128::from(ordered(hi)) - i128::from(ordered(lo)) >= i128::from(MIN_STEPS)
}

/// `v`'s place among the `f64`s, in order: neighbors differ by 1, and
/// both zeros are 0.
fn ordered(v: f64) -> i64 {
    let bits = v.to_bits() as i64;
    if bits < 0 { i64::MIN - bits } else { bits }
}

/// The name `line` defines: its first letter, before a `(`.
fn name_of(line: &str) -> Option<char> {
    let mut chars = line.trim_start().chars();
    let name = chars.next().filter(char::is_ascii_alphabetic)?;
    chars.as_str().trim_start().starts_with('(').then_some(name)
}

/// The definitions a plot's body holds, read a line at a time: blank
/// lines, and `name(x) = formula` each on a line of its own. Each line is
/// a formula, parsed with the names defined up to it as functions; what
/// it computes is checked, in terms of those above it.
pub(crate) fn body(b: &mut Body<'_, '_>) -> Vec<PlotFunction> {
    let src = b.src();
    let mut lines = Vec::new();
    while let Some(line) = b.line() {
        lines.push(line);
    }
    let names: Vec<Option<char>> = lines.iter().map(|l| name_of(&src[l.clone()])).collect();
    let mut definitions = Vec::new();
    let mut functions = Functions::new();
    let mut declared: Vec<char> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let text = &src[line.clone()];
        if text.trim().is_empty() {
            continue;
        }
        let content = line.start + text.len() - text.trim_start().len()..line.start + text.trim_end().len();
        if line_command(text).is_some_and(|c| c.name == "end") {
            let d = Diagnostic::error(content, format!("`{}` doesn't close this `@plot(…)`", text.trim_end()));
            b.out.report(d.help("end the plot with `@end(plot)`"));
            continue;
        }
        let Some(name) = names[i] else {
            let d = Diagnostic::error(content, "a plot holds its functions, one a line");
            b.out.report(d.help(BODY));
            continue;
        };
        let name_span = content.start..content.start + 1;
        if name == 'x' {
            let d = Diagnostic::error(name_span, "`x` is the variable; a function is named by another letter");
            b.out.report(d.help("write `f(x) = …`"));
            continue;
        }
        if declared.contains(&name) {
            let d = Diagnostic::error(name_span, format!("`{name}` is defined above"));
            b.out.report(d.help("define each function once, by a name of its own"));
            continue;
        }
        if definitions.len() == MAX_FUNCTIONS {
            let d = Diagnostic::error(content, format!("a plot draws at most {MAX_FUNCTIONS} functions"));
            b.out.report(d.help("draw the others in a plot of their own"));
            continue;
        }
        declared.push(name);
        let formula = math::read_with(src, content.clone(), Mode::Inline, &declared, b.out);
        for d in &formula.diagnostics {
            b.out.report(Diagnostic { span: d.span.start + content.start..d.span.end + content.start, ..d.clone() });
        }
        let definition = PlotFunction { name, math: src[content.clone()].to_owned(), span: content.clone(), formula };
        let later: Vec<char> = names[i + 1..].iter().flatten().copied().collect();
        let none = Expr { kind: ExprKind::Error, span: 0..0 };
        let body = match definition.body() {
            Some(body) => body,
            None if definition.formula.is_ok() => {
                let d = Diagnostic::error(content.clone(), format!("a function is defined as `{name}(x) = …`"));
                b.out.report(d.help(format!("write `{name}(x) =` and its value, in terms of `x`")));
                &none
            }
            // What is wrong with it is reported where it is parsed.
            None => &none,
        };
        for d in functions.define(name, &definition.math, body, &later) {
            b.out.report(Diagnostic { span: d.span.start + content.start..d.span.end + content.start, ..d });
        }
        definitions.push(definition);
    }
    definitions
}

impl PlotFunction {
    /// What the function's value is, right of its `=`, when its line is a
    /// definition: `name(x) = value`, one line, one `=`.
    pub fn body(&self) -> Option<&Expr> {
        if !self.formula.is_ok() {
            return None;
        }
        let [line] = self.formula.formula.lines.as_slice() else { return None };
        let ExprKind::Infix { first: Some(left), rest } = &line.expr.kind else { return None };
        let [(op, body)] = rest.as_slice() else { return None };
        let ExprKind::Apply { head, arg } = &left.kind else { return None };
        let named = matches!(head.kind, ExprKind::Letter(c) if c == self.name);
        let of_x = matches!(&arg.kind, ExprKind::Fenced { open: '(', close: ')', body: Some(x) }
            if matches!(x.kind, ExprKind::Letter('x')));
        (op.entry.name == "=" && named && of_x).then_some(body)
    }
}

impl Plot {
    /// The functions it defines, checked, in order: what a backend
    /// evaluates; none if any is wrong, as the document's diagnostics say.
    pub fn functions(&self) -> Option<Functions> {
        let names: Vec<char> = self.functions.iter().map(|d| d.name).collect();
        let mut functions = Functions::new();
        for (i, d) in self.functions.iter().enumerate() {
            let errors = functions.define(d.name, &d.math, d.body()?, &names[i + 1..]);
            if !errors.is_empty() {
                return None;
            }
        }
        Some(functions)
    }
}

impl Bound {
    /// The number it writes: a bound in the tree, and in an analysis that
    /// validates, is finite.
    pub fn value(&self) -> f64 {
        crate::args::finite(&self.value).unwrap_or(0.0)
    }
}

/// The plot its `opener` and `functions` describe; what is wrong goes to
/// `out`. How its arguments combine is checked only when `closed`.
pub(crate) fn plot(opener: Opener, functions: Vec<PlotFunction>, closed: bool, out: &mut Vec<Diagnostic>) -> Plot {
    let Opener { args, opening, label } = opener;
    let mut plot = Plot {
        xmin: None,
        xmax: None,
        ymin: None,
        ymax: None,
        caption: None,
        xlabel: None,
        ylabel: None,
        width: None,
        height: None,
        label,
        functions,
    };
    let mut set: Vec<(String, Span)> = Vec::new();
    for arg in args {
        let Some(key) = arg.key.clone() else {
            out.push(Diagnostic::error(arg.span, "a plot's arguments are `key=value`").help(USAGE));
            continue;
        };
        if !KEYS.iter().any(|(k, _)| *k == key) {
            let keys: Vec<String> = KEYS.iter().map(|(k, _)| format!("`{k}`")).collect();
            let d = Diagnostic::error(arg.span, format!("a plot has no `{key}`"));
            out.push(d.help(format!("it takes {}", keys.join(", "))));
            continue;
        }
        if set.iter().any(|(k, _)| *k == key) {
            out.push(Diagnostic::error(arg.span, format!("`{key}` is set twice")).help("set each once"));
            continue;
        }
        set.push((key.clone(), arg.span.clone()));
        match key.as_str() {
            "xmin" => plot.xmin = bound(&key, "-5", arg, out),
            "xmax" => plot.xmax = bound(&key, "5", arg, out),
            "ymin" => plot.ymin = bound(&key, "-1", arg, out),
            "ymax" => plot.ymax = bound(&key, "1", arg, out),
            "caption" => plot.caption = crate::figures::caption(arg.value, out),
            "xlabel" => plot.xlabel = crate::charts::named(arg, "an axis' title holds text", out),
            "ylabel" => plot.ylabel = crate::charts::named(arg, "an axis' title holds text", out),
            "width" => plot.width = crate::figures::size(&key, arg.value, out),
            _ => plot.height = crate::figures::size(&key, arg.value, out),
        }
    }
    if closed {
        combinations(&plot, &set, &opening, out);
    }
    plot
}

/// The number `arg` holds, for the bound `key`, written as `example`.
fn bound(key: &str, example: &str, arg: Arg, out: &mut Vec<Diagnostic>) -> Option<Bound> {
    let span = arg.value.span.clone();
    match arg.value.kind {
        ValueKind::Number(n) if crate::args::finite(&n).is_some() => Some(Bound { value: n, span }),
        ValueKind::Number(_) => {
            out.push(Diagnostic::error(span, format!("`{key}` is too large to compute with")));
            None
        }
        _ => {
            let d = Diagnostic::error(span, format!("`{key}` is a number"));
            out.push(d.help(format!("write `{key}={example}`, with no quotes")));
            None
        }
    }
}

/// What is wrong with how `plot`'s arguments, `set` where they are, and
/// its functions combine. Its `@plot(` is at `opening`.
fn combinations(plot: &Plot, set: &[(String, Span)], opening: &Span, out: &mut Vec<Diagnostic>) {
    let name = opening.start..opening.end - 1;
    let given = |key: &str| set.iter().find(|(k, _)| k == key).map(|(_, s)| s.clone());
    if given("xmin").is_none() || given("xmax").is_none() {
        let d = Diagnostic::error(name.clone(), "a plot gives `xmin` and `xmax`, the range of x it draws");
        out.push(d.help("write `xmin=-5, xmax=5`"));
    }
    range(("xmin", &plot.xmin), ("xmax", &plot.xmax), out);
    match (given("ymin"), given("ymax")) {
        (Some(at), None) | (None, Some(at)) => {
            let d = Diagnostic::error(at, "`ymin` and `ymax` are given together");
            out.push(d.help("give both, or neither, for a range worked out from the functions"));
        }
        _ => range(("ymin", &plot.ymin), ("ymax", &plot.ymax), out),
    }
    if plot.functions.is_empty() {
        out.push(Diagnostic::error(name, "a plot draws at least one function").help(BODY));
    }
}

/// What is wrong with the range from `lo` to `hi`, each named, when both
/// are numbers.
fn range((lo_key, lo): (&str, &Option<Bound>), (hi_key, hi): (&str, &Option<Bound>), out: &mut Vec<Diagnostic>) {
    let (Some(lo), Some(hi)) = (lo, hi) else { return };
    if lo.value() >= hi.value() {
        let d = Diagnostic::error(hi.span.clone(), format!("`{hi_key}` is more than `{lo_key}`"));
        out.push(d.help(format!("write the lesser number as `{lo_key}`")));
    } else if !wide_enough(lo.value(), hi.value()) {
        let d = Diagnostic::error(
            hi.span.clone(),
            format!("`{lo_key}` and `{hi_key}` are too close together for their size"),
        );
        out.push(d.help("draw a wider range"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::BlockKind;
    use crate::scope::ScopeKind;

    /// The plot `src` starts with, and its diagnostics, each the source it
    /// is at and its message.
    fn read(src: &str) -> (Plot, Vec<(String, String)>) {
        let a = crate::analyze(src);
        crate::scope::check(src, a.scopes()).unwrap_or_else(|i| panic!("scope {i}: {:?}", a.scopes()));
        a.validate().unwrap_or_else(|e| panic!("{e:?}"));
        let BlockKind::Plot(plot) = &a.document().blocks[0].kind else { panic!("{:?}", a.document().blocks) };
        let shown = a.diagnostics().iter().map(|d| (src[d.span.clone()].to_owned(), d.message.clone())).collect();
        ((**plot).clone(), shown)
    }

    fn errors(src: &str) -> Vec<(String, String)> {
        read(src).1
    }

    /// `body`'s lines in a plot from -5 to 5.
    fn plotted(body: &str) -> Vec<(String, String)> {
        errors(&format!("@plot(xmin=-5, xmax=5)\n{body}\n@end(plot)"))
    }

    fn pair(at: &str, message: &str) -> (String, String) {
        (at.to_owned(), message.to_owned())
    }

    const PLOT: &str = "@plot(xmin=-5, xmax=5.5, ymin=-1, ymax=30, caption=\"Functions\",\n      \
                        xlabel=\"x\", ylabel=\"y\") {#fig-f}\nf(x) = x^2\n\n  g(x) = f(x) + 1\nh (x) = @sin(x)^2\n@end(plot)\n";

    #[test]
    fn a_plot_is_its_range_and_its_functions() {
        let (plot, errors) = read(PLOT);
        assert!(errors.is_empty(), "{errors:?}");
        let bounds = [&plot.xmin, &plot.xmax, &plot.ymin, &plot.ymax].map(|b| b.as_ref().unwrap().value());
        assert_eq!(bounds, [-5.0, 5.5, -1.0, 30.0]);
        assert_eq!(&PLOT[plot.xmax.as_ref().unwrap().span.clone()], "5.5");
        assert_eq!(plot.caption.as_ref().map(|c| c.plain_text()).as_deref(), Some("Functions"));
        let titles = (plot.xlabel.as_ref().unwrap(), plot.ylabel.as_ref().unwrap());
        assert_eq!((titles.0.value.as_str(), titles.1.value.as_str()), ("x", "y"));
        assert_eq!(plot.label.as_deref(), Some("fig-f"));
        let names: Vec<char> = plot.functions.iter().map(|f| f.name).collect();
        assert_eq!(names, ['f', 'g', 'h']);
        let lines: Vec<&str> = plot.functions.iter().map(|f| &PLOT[f.span.clone()]).collect();
        assert_eq!(lines, ["f(x) = x^2", "g(x) = f(x) + 1", "h (x) = @sin(x)^2"]);
        let shapes: Vec<String> = plot.functions.iter().map(|f| f.formula.formula.shape()).collect();
        assert_eq!(
            shapes,
            [
                "((apply f x) = (sup x 2))",
                "((apply g x) = ((apply f x) + 1))",
                "((apply h x) = (sup (apply @sin x) 2))"
            ]
        );
        let bodies: Vec<String> =
            plot.functions.iter().map(|f| f.math[f.body().unwrap().span.clone()].to_owned()).collect();
        assert_eq!(bodies, ["x^2", "f(x) + 1", "@sin(x)^2"]);
        let functions = plot.functions().unwrap();
        assert_eq!(functions.evaluate(1, 3.0), Some(10.0));
    }

    #[test]
    fn a_plot_is_a_figure_numbered_with_images_and_charts() {
        let src = "@img(\"a.png\")\n\n@plot(xmin=0, xmax=1) {#fig-p}\nf(x) = x\n@end(plot)\n\nSee @ref(fig-p).";
        let a = crate::analyze(src);
        assert!(a.diagnostics().is_empty(), "{:?}", a.diagnostics());
        let numbers: Vec<Vec<u32>> = a.semantics().numbered().iter().map(|n| n.number.clone()).collect();
        assert_eq!(numbers, [vec![1], vec![2]]);
    }

    #[test]
    fn each_line_is_a_formula_in_the_plots_scope() {
        let src = "@plot(xmin=0, xmax=1)\nf(x) = \"t\" + @(x)\n@end(plot)";
        let a = crate::analyze(src);
        let scopes: Vec<_> = a.scopes().iter().map(|s| (s.kind, &src[s.content.clone()])).collect();
        assert!(scopes.contains(&(ScopeKind::Plot, "f(x) = \"t\" + @(x)")), "{scopes:?}");
        assert!(scopes.contains(&(ScopeKind::MathText, "t")), "{scopes:?}");
        assert!(scopes.contains(&(ScopeKind::MathGroup, "x")), "{scopes:?}");
        assert_eq!(a.scopes()[a.scope_at(src.find("f(x)").unwrap())].kind, ScopeKind::Plot);
        assert_eq!(a.scopes()[a.scope_at(src.find("xmax").unwrap())].kind, ScopeKind::BlockArguments);
        let (_, errors) = read(src);
        assert_eq!(
            errors,
            [pair("\"t\"", "`\"t\"` can't be evaluated"), pair("@(x)", "`@(…)` changes nothing here")],
            "the formula's own diagnostics, and what can't be evaluated, in order"
        );
    }

    #[test]
    fn its_arguments_are_checked() {
        let one = |args: &str| errors(&format!("@plot({args})\nf(x) = x\n@end(plot)"));
        assert_eq!(one("xmin=-5, xmax=5"), []);
        assert_eq!(one("xmin=-1.5, xmax=-0.5, ymin=0, ymax=0.001"), []);
        assert_eq!(one("xmin=\"-5\", xmax=5"), [pair("\"-5\"", "`xmin` is a number")]);
        assert_eq!(one("xmax=5"), [pair("@plot", "a plot gives `xmin` and `xmax`, the range of x it draws")]);
        assert_eq!(one(""), [pair("@plot", "a plot gives `xmin` and `xmax`, the range of x it draws")]);
        assert_eq!(one("xmin=5, xmax=-5"), [pair("-5", "`xmax` is more than `xmin`")]);
        assert_eq!(one("xmin=1, xmax=1"), [pair("1", "`xmax` is more than `xmin`")]);
        assert_eq!(one("xmin=-5, xmax=5, ymin=0"), [pair("ymin=0", "`ymin` and `ymax` are given together")]);
        assert_eq!(one("xmin=-5, xmax=5, ymin=1, ymax=0"), [pair("0", "`ymax` is more than `ymin`")]);
        assert_eq!(one("xmin=-5, xmax=5, xmin=1"), [pair("xmin=1", "`xmin` is set twice")]);
        assert_eq!(one("xmin=-5, xmax=5, zoom=2"), [pair("zoom=2", "a plot has no `zoom`")]);
        let unkeyed = [
            pair("@plot", "a plot gives `xmin` and `xmax`, the range of x it draws"),
            pair("-5", "a plot's arguments are `key=value`"),
        ];
        assert_eq!(one("-5, xmax=5"), unkeyed);
        let huge = format!("1{}", "0".repeat(400));
        assert_eq!(one(&format!("xmin=0, xmax={huge}")), [pair(&huge, "`xmax` is too large to compute with")]);
        assert_eq!(
            one("xmin=1000000000000, xmax=1000000000000.001"),
            [pair("1000000000000.001", "`xmin` and `xmax` are too close together for their size")]
        );
        assert_eq!(one("xmin=1000000000, xmax=1000000000.001"), [], "a millionth of a millionth is wide enough");
    }

    #[test]
    fn a_range_holds_enough_numbers_at_any_size() {
        let next = |v: f64| f64::from_bits(v.to_bits() + 1);
        assert!(wide_enough(-f64::MAX, f64::MAX));
        assert!(wide_enough(0.0, f64::MIN_POSITIVE));
        assert!(wide_enough(-1e-300, 1e-300));
        let tiny = f64::from_bits(1);
        assert!(!wide_enough(0.0, tiny), "the smallest subnormal");
        assert!(wide_enough(0.0, f64::from_bits(MIN_STEPS)));
        assert!(!wide_enough(0.0, f64::from_bits(MIN_STEPS - 1)));
        assert!(wide_enough(-f64::from_bits(MIN_STEPS / 2), f64::from_bits(MIN_STEPS / 2)), "across 0");
        assert!(!wide_enough(1.0, next(1.0)));
        assert!(!wide_enough(1.0, 1.0 + 2f64.powi(-41)));
        assert!(wide_enough(1.0, 1.0 + 2f64.powi(-40)));
        assert!(!wide_enough(f64::MAX / 2.0, f64::MAX / 2.0 * (1.0 + 2f64.powi(-41))));
        assert!(!wide_enough(1.0, 1.0) && !wide_enough(2.0, 1.0));
        assert!(!wide_enough(-0.0, 0.0));
    }

    #[test]
    fn its_lines_are_functions_defined_above_what_uses_them() {
        assert_eq!(plotted("f(x) = x\n\ng(x) = 2f(x)"), []);
        assert_eq!(plotted("f(x) = x\nx^2"), [pair("x^2", "a plot holds its functions, one a line")]);
        let bar = plotted("f(x) = x\n@bar(\"v\")");
        assert_eq!(bar, [pair("@bar(\"v\")", "a plot holds its functions, one a line")]);
        let end = plotted("f(x) = x\n@end(chart)");
        assert_eq!(end, [pair("@end(chart)", "`@end(chart)` doesn't close this `@plot(…)`")]);
        let x = plotted("f(x) = x\nx(x) = 1");
        assert_eq!(x, [pair("x", "`x` is the variable; a function is named by another letter")]);
        assert_eq!(plotted("f(x) = 1\nf(x) = 2"), [pair("f", "`f` is defined above")]);
        assert_eq!(plotted("f(y) = y"), [pair("f(y) = y", "a function is defined as `f(x) = …`")]);
        assert_eq!(plotted("f(x) + 1 = x"), [pair("f(x) + 1 = x", "a function is defined as `f(x) = …`")]);
        assert_eq!(plotted("f(x) = x = 1"), [pair("f(x) = x = 1", "a function is defined as `f(x) = …`")]);
        assert_eq!(plotted("f(x) = g(x)\ng(x) = x"), [pair("g", "`g` is defined below")]);
        assert_eq!(plotted("f(x) = f(x - 1)"), [pair("f", "`f` is defined in terms of itself")]);
        assert_eq!(plotted("f(x) = x +"), [pair("+", "`+` needs an operand after it")]);
        assert_eq!(
            plotted("f(x) = @sin^2(x)"),
            [pair("@sin^2", "a power of a function, `@sin^2(…)`, can't be evaluated yet")]
        );
        let many: Vec<String> = ('a'..='r').filter(|&c| c != 'x' && c != 'e').map(|c| format!("{c}(x) = x")).collect();
        let reported = plotted(&many.join("\n"));
        assert_eq!(reported, [pair(&many[MAX_FUNCTIONS], &format!("a plot draws at most {MAX_FUNCTIONS} functions"))]);
        let wrong = |body: &str| read(&format!("@plot(xmin=0, xmax=1)\nf(x) = x\n{body}\n@end(plot)")).0.functions();
        assert!(wrong("g(x) = y").is_none() && wrong("g(x) = x +").is_none() && wrong("g(x) = f(x)").is_some());
        let empty = errors("@plot(xmin=0, xmax=1)\n\n@end(plot)");
        assert_eq!(empty, [pair("@plot", "a plot draws at least one function")]);
    }

    #[test]
    fn an_unclosed_plot_runs_to_the_end_unchecked() {
        let (plot, errors) = read("@plot(xmin=0, xmax=1)\nf(x) = y\n");
        assert_eq!(errors, [pair("@plot", "`@plot(…)` isn't closed")]);
        assert_eq!(plot.functions.len(), 1);
        let (_, errors) = read("@plot(xmin=0,\ng = 1\n");
        assert_eq!(errors, [pair("@plot(", "`@plot(` isn't closed")]);
    }
}
