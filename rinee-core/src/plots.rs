//! Plots sampled and lowered to rinpdf's function plot, which lays it out
//! and draws it for the PDF and, as SVG, for the editor.
//!
//! A plot only sees the values it samples, at most [`MAX_EVALUATIONS`] a
//! function, the same ones each time. It never joins two samples across an
//! undefined one, and every point it draws is a sample or on the segment
//! between two neighbors. Jumps, asymptotes and narrow features between
//! samples are looked for, as far as the budget goes, and can be missed: a
//! narrower range resolves more.
//!
//! Values are any finite `f64`s: differences are taken on halves, so that
//! none overflows, and rinpdf places points on scaled axes.
//!
//! What a document's plots take to sample, together, is bounded too:
//! [`MAX_DOCUMENT_COST`].

use rinc::Diagnostic;
use rinc::ast::{BlockKind, Document, Plot, each_block};
use rinc::math::eval::Functions;
use rinc::plots::wide_enough;
use rinpdf::doc as pdf;

/// How many points of the x range each function is first sampled at,
/// both ends included.
pub const GRID: usize = 257;
/// The most times a function is evaluated in drawing a plot.
pub const MAX_EVALUATIONS: usize = 2_048;
/// How many times the boundary of a gap, or a jump, is halved.
const BISECTIONS: u32 = 24;
/// How many times a stretch of a curve off its chord is halved.
const REFINEMENTS: u32 = 6;
/// How far off its chord, in plot heights, a midpoint may be.
const OFF_CHORD: f64 = 1.0 / 512.0;

/// The most operations sampling a document's plots may take, all of them
/// together: about a second's work. Each plot is bounded on its own, but a
/// document may hold many.
pub const MAX_DOCUMENT_COST: u64 = 1_000_000_000;

/// The most operations sampling `plot` takes: each of its functions'
/// cost at one x, [`MAX_EVALUATIONS`] times; none for a plot whose source
/// has errors, which isn't sampled.
pub fn cost(plot: &Plot) -> u64 {
    let Some(functions) = plot.functions() else { return 0 };
    let at_one_x = (0..functions.len()).map(|n| functions.cost(n)).fold(0, u64::saturating_add);
    at_one_x.saturating_mul(MAX_EVALUATIONS as u64)
}

/// Where each plot of `doc` past its budget starts: in the document's
/// order, a plot is sampled if it fits in [`MAX_DOCUMENT_COST`] with those
/// before it that are.
pub fn past_budget(doc: &Document) -> Vec<usize> {
    let (mut spent, mut past) = (0_u64, Vec::new());
    each_block(&doc.blocks, &mut |b| {
        let BlockKind::Plot(plot) = &b.kind else { return };
        match spent.checked_add(cost(plot)).filter(|&total| total <= MAX_DOCUMENT_COST) {
            Some(total) => spent = total,
            None => past.push(b.span.start),
        }
    });
    past
}

/// `plot` sampled and lowered for rinpdf, its sizes' `em` that many points,
/// with what sampling found to warn of; or nothing, for a plot whose
/// functions or ranges have errors, which the document's check reports.
pub fn lower(plot: &Plot, em: f32) -> Option<(pdf::Chart, Vec<Diagnostic>)> {
    let functions = plot.functions()?;
    let (xmin, xmax) = (plot.xmin.as_ref()?, plot.xmax.as_ref()?);
    let x = (xmin.value(), xmax.value());
    let given = match (&plot.ymin, &plot.ymax) {
        (Some(lo), Some(hi)) => Some((lo.value(), hi.value())),
        (None, None) => None,
        _ => return None,
    };
    if functions.is_empty() || !wide_enough(x.0, x.1) || given.is_some_and(|(lo, hi)| !wide_enough(lo, hi)) {
        return None;
    }
    let mut sampled: Vec<Sampled> = (0..functions.len()).map(|n| Sampled::grid(&functions, n, x)).collect();
    for s in &mut sampled {
        s.edges(&functions);
        s.jumps(&functions);
    }
    let (y, fit_y) = match given {
        Some(y) => (y, false),
        None => (fitted(&sampled), true),
    };
    let mut warnings = Vec::new();
    let mut curves = Vec::new();
    for (s, d) in sampled.iter_mut().zip(&plot.functions) {
        s.refine(&functions, y);
        let name = d.span.start..d.span.start + 1;
        let defined: Vec<f64> = s.samples.iter().filter_map(|p| p.1).collect();
        if defined.is_empty() {
            let (lo, hi) = (&xmin.value, &xmax.value);
            let message = format!("no sampled x between {lo} and {hi} gives `{}` a real value", d.name);
            warnings.push(Diagnostic::warning(name, message).help("check its definition, or plot another range"));
        } else if !fit_y && (defined.iter().all(|v| *v > y.1) || defined.iter().all(|v| *v < y.0)) {
            let side = if defined[0] > y.1 { "above" } else { "below" };
            let message = format!("every sampled value of `{}` is {side} the y range", d.name);
            warnings.push(Diagnostic::warning(name, message).help("widen `ymin` and `ymax`, or leave them out"));
        }
        curves.push(pdf::Curve { label: format!("{}(x)", d.name), runs: s.runs() });
    }
    let text = |q: &Option<rinc::ast::Quoted>| q.as_ref().map(|q| q.value.clone());
    let size = |s: &Option<rinc::ast::Size>| s.as_ref().and_then(|s| crate::pdf::length(&s.value, em));
    let lowered = pdf::Plot::Functions { x, y, fit_y, curves, xlabel: text(&plot.xlabel), ylabel: text(&plot.ylabel) };
    Some((pdf::Chart { plot: lowered, width: size(&plot.width), height: size(&plot.height) }, warnings))
}

/// `b − a`, halved: never overflowing, for any finite `a` and `b`.
fn half_difference(a: f64, b: f64) -> f64 {
    b / 2.0 - a / 2.0
}

/// The point halfway from `a` to `b`, if there is one strictly between.
fn midpoint(a: f64, b: f64) -> Option<f64> {
    let m = a / 2.0 + b / 2.0;
    (a.min(b) < m && m < a.max(b)).then_some(m)
}

/// The y range for `sampled`, worked out: the least and greatest value of
/// any grid, but those either side of an asymptote; −1 to 1 for none; a
/// range too narrow for its size widened around its middle.
fn fitted(sampled: &[Sampled]) -> (f64, f64) {
    let values = sampled.iter().flat_map(|s| {
        s.samples[..GRID].iter().enumerate().filter(|(i, _)| !s.beside_asymptote(*i)).filter_map(|(_, p)| p.1)
    });
    let (lo, hi) = values.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)));
    if lo > hi {
        return (-1.0, 1.0);
    }
    if wide_enough(lo, hi) {
        return (lo, hi);
    }
    let c = lo / 2.0 + hi / 2.0;
    let w = (c.abs() / 8.0).max(1.0);
    ((c - w).max(-f64::MAX), (c + w).min(f64::MAX))
}

/// What sampling a function found.
struct Sampled {
    n: usize,
    /// Each `x` sampled, with the value there: the grid's first, in order,
    /// then the others as found.
    samples: Vec<(f64, Option<f64>)>,
    /// The samples the curve breaks after, by `x`: before a jump or an
    /// asymptote.
    breaks: Vec<f64>,
    /// The grid intervals, by their left point, an asymptote is in.
    asymptotes: Vec<usize>,
}

impl Sampled {
    /// Function `n` sampled at [`GRID`] points from `x.0` to `x.1`.
    fn grid(functions: &Functions, n: usize, (lo, hi): (f64, f64)) -> Self {
        let last = (GRID - 1) as f64;
        let samples = (0..GRID)
            .map(|i| {
                let t = i as f64 / last;
                // Exact at both ends; finite between, for any finite ends.
                let x = if i == GRID - 1 { hi } else { lo * (1.0 - t) + hi * t };
                (x, functions.evaluate(n, x))
            })
            .collect();
        Self { n, samples, breaks: Vec::new(), asymptotes: Vec::new() }
    }

    fn left(&self) -> usize {
        MAX_EVALUATIONS - self.samples.len()
    }

    fn sample(&mut self, functions: &Functions, x: f64) -> Option<f64> {
        let y = functions.evaluate(self.n, x);
        self.samples.push((x, y));
        y
    }

    fn beside_asymptote(&self, i: usize) -> bool {
        self.asymptotes.iter().any(|&a| i == a || i == a + 1)
    }

    /// Each boundary between a defined grid point and an undefined one,
    /// halved toward, so that the curve ends near it.
    fn edges(&mut self, functions: &Functions) {
        for i in 0..GRID - 1 {
            let (a, b) = (self.samples[i], self.samples[i + 1]);
            let (mut defined, mut undefined) = match (a.1, b.1) {
                (Some(_), None) => (a.0, b.0),
                (None, Some(_)) => (b.0, a.0),
                _ => continue,
            };
            for _ in 0..BISECTIONS {
                let Some(m) = midpoint(defined, undefined).filter(|_| self.left() > 0) else { break };
                match self.sample(functions, m) {
                    Some(_) => defined = m,
                    None => undefined = m,
                }
            }
        }
    }

    /// Grid intervals whose jump is more than twice a neighbor's, the
    /// largest first, each halved toward its larger half: a jump that
    /// shrinks is a steep curve; one that doesn't is a step, and one that
    /// grows an asymptote, where the curve breaks.
    fn jumps(&mut self, functions: &Functions) {
        let jump = |s: &Self, i: usize| match (s.samples[i].1, s.samples[i + 1].1) {
            (Some(a), Some(b)) => half_difference(a, b).abs(),
            _ => 0.0,
        };
        let jumps: Vec<f64> = (0..GRID - 1).map(|i| jump(self, i)).collect();
        // The smaller neighbor's: beside a pole, the grid point nearest it
        // makes one neighbor's jump large too.
        let around = |i: usize| {
            let before = if i == 0 { f64::INFINITY } else { jumps[i - 1] };
            let after = jumps.get(i + 1).copied().unwrap_or(f64::INFINITY);
            before.min(after)
        };
        let mut candidates: Vec<usize> =
            (0..GRID - 1).filter(|&i| jumps[i] > 0.0 && jumps[i] / 2.0 > around(i)).collect();
        // Largest first; the same order each time.
        candidates.sort_by(|&a, &b| jumps[b].total_cmp(&jumps[a]).then(a.cmp(&b)));
        for i in candidates {
            if self.left() == 0 {
                break;
            }
            let ((mut a, ya), (mut b, yb)) = (self.samples[i], self.samples[i + 1]);
            let (Some(mut ya), Some(mut yb)) = (ya, yb) else { continue };
            let mut defined = true;
            for _ in 0..BISECTIONS {
                let Some(m) = midpoint(a, b).filter(|_| self.left() > 0) else { break };
                let Some(ym) = self.sample(functions, m) else {
                    // A gap: the undefined sample breaks the curve.
                    defined = false;
                    break;
                };
                if half_difference(ya, ym).abs() >= half_difference(ym, yb).abs() {
                    (b, yb) = (m, ym);
                } else {
                    (a, ya) = (m, ym);
                }
            }
            let last = half_difference(ya, yb).abs();
            if defined && last > jumps[i] / 4.0 {
                self.breaks.push(a);
                if last > jumps[i] {
                    self.asymptotes.push(i);
                }
            }
        }
    }

    /// Each stretch of the curve whose midpoint is off its chord by more
    /// than [`OFF_CHORD`] of the y range halved, breadth first, left to
    /// right, while the budget lasts.
    fn refine(&mut self, functions: &Functions, (lo, hi): (f64, f64)) {
        let height = half_difference(lo, hi);
        let mut stretches: Vec<((f64, f64), (f64, f64))> = self.joined();
        for _ in 0..REFINEMENTS {
            let mut next = Vec::new();
            for ((a, ya), (b, yb)) in stretches {
                let Some(m) = midpoint(a, b).filter(|_| self.left() > 0) else { continue };
                let Some(ym) = self.sample(functions, m) else { continue };
                // On halves: |ym − (ya + yb)/2| against the height.
                let off = (ym / 2.0 - (ya / 4.0 + yb / 4.0)).abs();
                if off > OFF_CHORD * height {
                    next.extend([((a, ya), (m, ym)), ((m, ym), (b, yb))]);
                }
            }
            stretches = next;
        }
    }

    /// The samples in order of `x`, each once.
    fn sorted(&self) -> Vec<(f64, Option<f64>)> {
        let mut samples = self.samples.clone();
        samples.sort_by(|a, b| a.0.total_cmp(&b.0));
        samples.dedup_by(|a, b| a.0 == b.0);
        samples
    }

    /// Neighboring samples the curve joins: both defined, no break between.
    fn joined(&self) -> Vec<((f64, f64), (f64, f64))> {
        let samples = self.sorted();
        samples
            .windows(2)
            .filter_map(|w| match (w[0], w[1]) {
                ((a, Some(ya)), (b, Some(yb))) if !self.breaks.contains(&a) => Some(((a, ya), (b, yb))),
                _ => None,
            })
            .collect()
    }

    /// The curve's runs: its defined samples in order, cut at undefined
    /// ones and at breaks.
    fn runs(&self) -> Vec<Vec<(f64, f64)>> {
        let mut runs = Vec::new();
        let mut run = Vec::new();
        for (x, y) in self.sorted() {
            match y {
                Some(y) => run.push((x, y)),
                None => runs.extend((!run.is_empty()).then(|| std::mem::take(&mut run))),
            }
            if self.breaks.contains(&x) && !run.is_empty() {
                runs.push(std::mem::take(&mut run));
            }
        }
        runs.extend((!run.is_empty()).then_some(run));
        runs
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rinc::ast::BlockKind;

    fn plot(src: &str) -> Plot {
        let a = rinc::analyze(src);
        let BlockKind::Plot(plot) = &a.document().blocks[0].kind else { panic!("{:?}", a.document().blocks) };
        (**plot).clone()
    }

    /// The plot of `body`'s functions from `xmin` to `xmax`, lowered, and
    /// the messages of its warnings.
    fn lowered(args: &str, body: &str) -> (pdf::Plot, Vec<String>) {
        let p = plot(&format!("@plot({args})\n{body}\n@end(plot)"));
        let (chart, warnings) = lower(&p, 11.0).expect("lowered");
        (chart.plot, warnings.into_iter().map(|d| d.message).collect())
    }

    fn curves(args: &str, body: &str) -> (Vec<pdf::Curve>, (f64, f64)) {
        let (pdf::Plot::Functions { curves, y, .. }, _) = lowered(args, body) else { panic!() };
        (curves, y)
    }

    #[test]
    fn a_smooth_curve_is_one_run_through_the_grid_and_more() {
        let (curves, y) = curves("xmin=-5, xmax=5", "f(x) = x^2\ng(x) = @sin(x)");
        assert_eq!(curves.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(), ["f(x)", "g(x)"]);
        for c in &curves {
            assert_eq!(c.runs.len(), 1, "{}", c.label);
            let run = &c.runs[0];
            assert!(run.len() >= GRID && run.len() <= MAX_EVALUATIONS, "{}", run.len());
            assert_eq!((run[0].0, run[run.len() - 1].0), (-5.0, 5.0));
            assert!(run.windows(2).all(|w| w[0].0 < w[1].0), "in order, each once");
        }
        assert!(y.0 > -1.0 && y.0 < -0.9999 && y.1 == 25.0, "from the grid's values: {y:?}");
    }

    #[test]
    fn a_curve_ends_near_where_it_stops_being_defined() {
        let (curves, _) = curves("xmin=-1, xmax=1", "f(x) = @sqrt(x)\ng(x) = @ln(x^2)");
        let sqrt = &curves[0].runs;
        assert_eq!(sqrt.len(), 1);
        assert!(sqrt[0][0].0 < 1e-6, "reaches near 0: {}", sqrt[0][0].0);
        // `@ln(x^2)` is undefined only at 0, which is on the grid.
        assert_eq!(curves[1].runs.len(), 2);
    }

    #[test]
    fn steps_and_asymptotes_break_the_curve_and_steep_curves_dont() {
        let (curves, y) =
            curves("xmin=-1, xmax=1.1", "f(x) = @floor(x)\ng(x) = 1/x\nh(x) = @arctan(1000x)\nk(x) = @tan(x + 1.5)");
        let runs: Vec<usize> = curves.iter().map(|c| c.runs.len()).collect();
        assert_eq!(runs, [3, 2, 1, 2], "floor steps at 0 and 1; 1/x at 0; tan at π/2 − 1.5");
        // The y range leaves out the values beside the asymptotes.
        assert!(y.1 < 300.0 && y.0 > -300.0, "{y:?}");
    }

    #[test]
    fn a_flat_or_empty_range_is_widened() {
        assert_eq!(curves("xmin=0, xmax=1", "f(x) = 3").1, (-1.0 + 3.0, 1.0 + 3.0));
        assert_eq!(curves("xmin=0, xmax=1", "f(x) = 800").1, (700.0, 900.0));
        let (_, (lo, hi)) = curves("xmin=0, xmax=1", "f(x) = 8 * 10^307");
        assert_eq!((lo, hi), (7e307, 9e307));
        // The end past the largest float is held there.
        let (_, (lo, hi)) = curves("xmin=0, xmax=1", "f(x) = 1.7 * 10^308");
        assert!(lo == 1.7e308 - 1.7e308 / 8.0 && hi == f64::MAX, "{lo} {hi}");
        let (curves, y) = curves("xmin=0, xmax=1", "f(x) = @sqrt(-1 - x)");
        assert_eq!((curves[0].runs.len(), y), (0, (-1.0, 1.0)));
    }

    #[test]
    fn sampling_finds_nothing_to_warn_of_and_said_so() {
        let (_, warnings) = lowered("xmin=-5, xmax=5", "f(x) = @sqrt(-1 - x^2)\ng(x) = x");
        assert_eq!(warnings, ["no sampled x between -5 and 5 gives `f` a real value"]);
        let (_, warnings) = lowered("xmin=-5, xmax=5, ymin=0, ymax=1", "f(x) = x^2 + 2\ng(x) = -2\nh(x) = 10x");
        assert_eq!(
            warnings,
            ["every sampled value of `f` is above the y range", "every sampled value of `g` is below the y range"]
        );
    }

    #[test]
    fn a_plot_with_errors_isnt_lowered() {
        for src in ["f(x) = y", "f(x) = x +", "f(x) = g(x)\ng(x) = x"] {
            assert!(lower(&plot(&format!("@plot(xmin=0, xmax=1)\n{src}\n@end(plot)")), 11.0).is_none(), "{src}");
        }
        assert!(lower(&plot("@plot(xmax=1)\nf(x) = x\n@end(plot)"), 11.0).is_none());
        assert!(lower(&plot("@plot(xmin=1, xmax=1)\nf(x) = x\n@end(plot)"), 11.0).is_none());
        assert!(lower(&plot("@plot(xmin=0, xmax=1, ymin=0)\nf(x) = x\n@end(plot)"), 11.0).is_none(), "one y bound");
    }

    #[test]
    fn sampling_is_bounded_and_finite_at_the_floats_extremes() {
        let max = "179769313486231570000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000";
        let tiny = "0.000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000002";
        let bodies = "f(x) = x\ng(x) = 1/x\nh(x) = x^3\nk(x) = 5\nm(x) = @tan(x)";
        for args in
            [format!("xmin=-{max}, xmax={max}"), format!("xmin=0, xmax={tiny}"), format!("xmin=-{tiny}, xmax={tiny}")]
        {
            let (pdf::Plot::Functions { x, y, curves, .. }, _) = lowered(&args, bodies) else { panic!() };
            assert!(wide_enough(x.0, x.1) && wide_enough(y.0, y.1), "{args}: {x:?} {y:?}");
            for c in &curves {
                let points: usize = c.runs.iter().map(Vec::len).sum();
                assert!(points <= MAX_EVALUATIONS, "{}: {points}", c.label);
                assert!(c.runs.iter().flatten().all(|(x, y)| x.is_finite() && y.is_finite()));
            }
            let chart = pdf::Chart {
                plot: pdf::Plot::Functions { x, y, fit_y: true, curves, xlabel: None, ylabel: None },
                width: None,
                height: None,
            };
            assert!(rinpdf::chart_svg(&chart, rinpdf::doc::Paper::A4, None, None).is_ok(), "{args}");
        }
    }

    #[test]
    fn a_documents_plots_are_sampled_within_its_budget() {
        // Each function costs 999 operations at one x.
        let costly: String =
            ('a'..='q').filter(|&c| c != 'e').take(16).map(|c| format!("{c}(x) = x{}\n", " + x".repeat(499))).collect();
        let one = format!("@plot(xmin=0, xmax=1)\n{costly}@end(plot)\n\n");
        assert_eq!(cost(&plot(&one)), 16 * 999 * MAX_EVALUATIONS as u64);
        let fit = (MAX_DOCUMENT_COST / cost(&plot(&one))) as usize;
        let cheap = "@plot(xmin=0, xmax=1)\nf(x) = x\n@end(plot)\n\n";
        let src = format!("{}{cheap}{}", one.repeat(fit), one.repeat(2));
        let a = rinc::analyze(src.as_str());
        let starts: Vec<usize> = src.match_indices("@plot(").map(|(i, _)| i).collect();
        // The cheap one still fits; the two after it don't.
        assert_eq!(past_budget(a.document()), starts[fit + 1..]);
        let errors: Vec<(usize, String)> = crate::diagnostics::check(&a)
            .into_iter()
            .filter(|d| d.is_error())
            .map(|d| (d.span.start, d.message))
            .collect();
        let said = "this plot may take the document's plots past 1,000,000,000 operations to draw";
        assert_eq!(errors, starts[fit + 1..].iter().map(|&at| (at, said.to_owned())).collect::<Vec<_>>());
        assert_eq!(cost(&plot("@plot(xmin=0, xmax=1)\nf(x) = y\n@end(plot)")), 0, "not sampled");
    }

    #[test]
    fn the_same_plot_samples_the_same_points() {
        let body = "f(x) = @sin(1/x)\ng(x) = @floor(10@sin(x))";
        assert_eq!(lowered("xmin=-3, xmax=3", body), lowered("xmin=-3, xmax=3", body));
    }
}
